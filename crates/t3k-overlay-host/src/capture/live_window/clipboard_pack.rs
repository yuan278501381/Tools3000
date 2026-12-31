//! 截图交付策略决策与单遍多格式剪贴板打包 (`clipboard_pack.rs`)。
//!
//! 1:1 对齐 `v1.7.25` (`CaptureState.h` & `ClipboardUtils.cpp`)：
//! 1. 关闭「自动复制到剪贴板」且同时关闭「自动保存」时，默认确认绝不强行覆写剪贴板，也不偷偷写历史/侧车；
//! 2. 锁外单遍 PNG 编码并复用至剪贴板 `"PNG"` 格式与 `CF_HDROP` 临时文件（如开启 `/capture/copyAsDropFile`
//!    且尚无已落盘文件），避免重复编码；
//! 3. 按是否含真实透明通道自动补齐 32bpp `BI_BITFIELDS` sRGB `CF_DIBV5` 与 24bpp 白底预乘 `CF_DIB`。

use std::path::{Path, PathBuf};

use serde_json::Value;
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::native_win::now_epoch_ms;

/// 未压缩 DIB 安全上限（64 MiB，防超大长图 OOM）。
const MAX_UNCOMPRESSED_DIB_BYTES: usize = 64 * 1024 * 1024;
/// 剪贴板 `CF_HDROP` 临时 PNG 最大保留数（清理陈旧临时文件）。
const MAX_CLIPBOARD_TEMP_DROP_FILES: usize = 24;

/// 常规截屏确认出口策略（Enter / 双击 / 工具栏勾号）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfirmDeliveryPolicy {
    pub save_to_file: bool,
    pub copy_to_clipboard: bool,
    pub record_history: bool,
    pub save_sidecar: bool,
}

/// 1:1 对齐 `v1.7.25` (`CaptureState.h:417-436`)：
/// 双关配置下绝不强行覆写剪贴板，也不记录历史或落盘侧车缓存。
#[inline]
pub const fn resolve_confirm_delivery_policy(
    copy_to_clipboard: bool,
    save_to_file: bool,
) -> ConfirmDeliveryPolicy {
    let has_output = copy_to_clipboard || save_to_file;
    ConfirmDeliveryPolicy {
        save_to_file,
        copy_to_clipboard,
        record_history: has_output,
        save_sidecar: has_output,
    }
}

/// 从配置 JSON 解析 `/capture/copyAsDropFile`（缺省 `false`）。
pub fn resolve_copy_as_drop_file_from_cfg(cfg: &Value) -> bool {
    cfg.get("capture")
        .and_then(|c| c.get("copyAsDropFile"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 检测 `Bgra8Straight` 图像是否包含任意非完全不透明像素 (`alpha < 255`)。
pub fn image_has_non_opaque_alpha(bgra: &ImageBuf) -> bool {
    let w = bgra.width() as usize;
    let h = bgra.height() as usize;
    let stride = bgra.stride();
    let bytes = bgra.as_bytes();
    for y in 0..h {
        let row = &bytes[y * stride..y * stride + w * 4];
        for px in row.as_chunks::<4>().0 {
            if px[3] < 255 {
                return true;
            }
        }
    }
    false
}

/// 构造 24bpp BGR 白底预乘 Bottom-Up `CF_DIB` 字节载荷（兼容不支持 Alpha 通道的老式 Win32 应用）。
pub fn build_dib_24bpp_white_bg_bytes(bgra: &ImageBuf) -> Option<Vec<u8>> {
    let w = bgra.width() as usize;
    let h = bgra.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let row_bytes = w.checked_mul(3)?;
    let padded_stride = (row_bytes + 3) & !3;
    let img_bytes = padded_stride.checked_mul(h)?;
    if img_bytes > MAX_UNCOMPRESSED_DIB_BYTES {
        return None;
    }
    let hdr_size = 40usize;
    let mut out = vec![0u8; hdr_size + img_bytes];
    // BITMAPINFOHEADER (40 bytes, bottom-up positive biHeight, 24bpp BI_RGB)
    out[0..4].copy_from_slice(&(hdr_size as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(w as i32).to_le_bytes());
    out[8..12].copy_from_slice(&(h as i32).to_le_bytes());
    out[12..14].copy_from_slice(&1u16.to_le_bytes());
    out[14..16].copy_from_slice(&24u16.to_le_bytes());
    out[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out[20..24].copy_from_slice(&(img_bytes as u32).to_le_bytes());

    let src = bgra.as_bytes();
    let src_stride = bgra.stride();
    for y in 0..h {
        let src_y = h - 1 - y;
        let srow = &src[src_y * src_stride..src_y * src_stride + w * 4];
        let drow = &mut out[hdr_size + y * padded_stride..hdr_size + y * padded_stride + row_bytes];
        for x in 0..w {
            let so = x * 4;
            let doff = x * 3;
            let a = srow[so + 3] as u32;
            if a == 255 {
                drow[doff] = srow[so];
                drow[doff + 1] = srow[so + 1];
                drow[doff + 2] = srow[so + 2];
            } else if a == 0 {
                drow[doff] = 255;
                drow[doff + 1] = 255;
                drow[doff + 2] = 255;
            } else {
                let inv = 255 - a;
                drow[doff] = ((srow[so] as u32 * a + 255 * inv + 127) / 255) as u8;
                drow[doff + 1] = ((srow[so + 1] as u32 * a + 255 * inv + 127) / 255) as u8;
                drow[doff + 2] = ((srow[so + 2] as u32 * a + 255 * inv + 127) / 255) as u8;
            }
        }
    }
    Some(out)
}

/// 构造 32bpp BGRA Bottom-Up `CF_DIBV5` (`BITMAPV5HEADER` + `BI_BITFIELDS` + `LCS_sRGB`)，完整保留圆角/阴影/美化壳透明通道。
pub fn build_dibv5_bytes(bgra: &ImageBuf) -> Option<Vec<u8>> {
    let w = bgra.width() as usize;
    let h = bgra.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let stride32 = w.checked_mul(4)?;
    let img_bytes = stride32.checked_mul(h)?;
    if img_bytes > MAX_UNCOMPRESSED_DIB_BYTES {
        return None;
    }
    let hdr_size = 124usize;
    let mut out = vec![0u8; hdr_size + img_bytes];
    // BITMAPV5HEADER (124 bytes)
    out[0..4].copy_from_slice(&(hdr_size as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(w as i32).to_le_bytes());
    out[8..12].copy_from_slice(&(h as i32).to_le_bytes()); // positive = bottom-up
    out[12..14].copy_from_slice(&1u16.to_le_bytes());
    out[14..16].copy_from_slice(&32u16.to_le_bytes());
    out[16..20].copy_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
    out[20..24].copy_from_slice(&(img_bytes as u32).to_le_bytes());
    out[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes()); // bV5RedMask
    out[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes()); // bV5GreenMask
    out[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes()); // bV5BlueMask
    out[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes()); // bV5AlphaMask
    out[56..60].copy_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB ('sRGB')
    out[108..112].copy_from_slice(&4u32.to_le_bytes()); // LCS_GM_IMAGES

    let src = bgra.as_bytes();
    let src_stride = bgra.stride();
    for y in 0..h {
        let src_y = h - 1 - y;
        let srow = &src[src_y * src_stride..src_y * src_stride + stride32];
        let drow = &mut out[hdr_size + y * stride32..hdr_size + (y + 1) * stride32];
        drow.copy_from_slice(srow);
    }
    Some(out)
}

/// 构造标准 Windows `CF_HDROP` (`DROPFILES`, `fWide = TRUE`, 双 NULL 终止 UTF-16LE)。
pub fn build_hdrop_bytes(paths: &[&Path]) -> Option<Vec<u8>> {
    let mut utf16_units: Vec<u16> = Vec::new();
    for p in paths {
        let s = p.to_string_lossy();
        if s.trim().is_empty() {
            continue;
        }
        utf16_units.extend(s.encode_utf16());
        utf16_units.push(0);
    }
    if utf16_units.is_empty() {
        return None;
    }
    utf16_units.push(0); // 双 NULL 终止

    const DROPFILES_SIZE: usize = 20;
    let mut out = vec![0u8; DROPFILES_SIZE + utf16_units.len() * 2];
    out[0..4].copy_from_slice(&(DROPFILES_SIZE as u32).to_le_bytes()); // pFiles
    out[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide = TRUE
    for (i, unit) in utf16_units.iter().enumerate() {
        let off = DROPFILES_SIZE + i * 2;
        out[off..off + 2].copy_from_slice(&unit.to_le_bytes());
    }
    Some(out)
}

/// 锁外预构的剪贴板多格式写入包。
#[derive(Debug, Clone)]
pub struct ClipboardImagePack {
    pub png_bytes: Vec<u8>,
    pub dib_bytes: Option<Vec<u8>>,
    pub dibv5_bytes: Option<Vec<u8>>,
    pub hdrop_bytes: Option<Vec<u8>>,
    pub drop_file_path: Option<PathBuf>,
}

fn prune_stale_temp_drop_files(temp_dir: &Path, keep_path: &Path) {
    let Ok(rd) = std::fs::read_dir(temp_dir) else {
        return;
    };
    let mut entries: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p == keep_path || !p.is_file() {
                return None;
            }
            let name = p.file_name()?.to_str()?;
            if !name.starts_with("Tools3000_clip_") || !name.ends_with(".png") {
                return None;
            }
            let mtime = e.metadata().ok()?.modified().ok()?;
            Some((mtime, p))
        })
        .collect();
    if entries.len() <= MAX_CLIPBOARD_TEMP_DROP_FILES {
        return;
    }
    entries.sort_by_key(|(t, _)| *t);
    let drop_cnt = entries.len().saturating_sub(MAX_CLIPBOARD_TEMP_DROP_FILES);
    for (_, old_path) in entries.into_iter().take(drop_cnt) {
        let _ = std::fs::remove_file(old_path);
    }
}

/// 锁外单遍构造 `PNG` / `CF_DIB` / `CF_DIBV5` / `CF_HDROP` 全格式剪贴板载荷。
pub fn prepare_clipboard_image_pack(
    img: &ImageBuf,
    pre_encoded_png: Option<&[u8]>,
    preferred_file_path: Option<&Path>,
    copy_as_drop_file: bool,
    temp_dir: &Path,
) -> Option<ClipboardImagePack> {
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let png_bytes = match pre_encoded_png {
        Some(bytes) if !bytes.is_empty() => bytes.to_vec(),
        _ => t3k_capture_markup::encode_image_png_bytes(&bgra, png::Compression::Fast)
            .unwrap_or_default(),
    };
    let dib_bytes = build_dib_24bpp_white_bg_bytes(&bgra);
    let dibv5_bytes = if image_has_non_opaque_alpha(&bgra) {
        build_dibv5_bytes(&bgra)
    } else {
        None
    };

    let mut drop_file_path: Option<PathBuf> = None;
    let mut hdrop_bytes: Option<Vec<u8>> = None;
    if copy_as_drop_file {
        if let Some(p) = preferred_file_path
            && p.is_file()
        {
            drop_file_path = Some(p.to_path_buf());
        } else if !png_bytes.is_empty() {
            let _ = std::fs::create_dir_all(temp_dir);
            let tmp_path = temp_dir.join(format!("Tools3000_clip_{}.png", now_epoch_ms()));
            if t3k_system::fs_atomic::atomic_write_bytes(&tmp_path, &png_bytes, false).is_ok() {
                prune_stale_temp_drop_files(temp_dir, &tmp_path);
                drop_file_path = Some(tmp_path);
            }
        }
        if let Some(ref p) = drop_file_path {
            hdrop_bytes = build_hdrop_bytes(&[p.as_path()]);
        }
    }

    if png_bytes.is_empty() && dib_bytes.is_none() && dibv5_bytes.is_none() {
        return None;
    }
    Some(ClipboardImagePack {
        png_bytes,
        dib_bytes,
        dibv5_bytes,
        hdrop_bytes,
        drop_file_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hist_071_confirm_delivery_policy_never_forces_copy_when_both_disabled() {
        // 双关配置下绝不强行覆写剪贴板，也不记录历史与侧车
        let both_off = resolve_confirm_delivery_policy(false, false);
        assert!(!both_off.copy_to_clipboard);
        assert!(!both_off.save_to_file);
        assert!(!both_off.record_history);
        assert!(!both_off.save_sidecar);

        // 仅开自动保存时：不碰剪贴板，允许记录历史与侧车
        let save_only = resolve_confirm_delivery_policy(false, true);
        assert!(!save_only.copy_to_clipboard);
        assert!(save_only.save_to_file);
        assert!(save_only.record_history);
        assert!(save_only.save_sidecar);

        // 仅开自动复制 / 双开时正常复制并记录历史
        let copy_only = resolve_confirm_delivery_policy(true, false);
        assert!(copy_only.copy_to_clipboard);
        assert!(!copy_only.save_to_file);
        assert!(copy_only.record_history);
    }

    #[test]
    fn hist_071_copy_as_drop_file_packs_single_pass_png_dibv5_and_hdrop() {
        // 含半透明像素的 2x2 图像（模拟圆角/阴影/美化外壳）
        let mut img = ImageBuf::new_zeroed(2, 2, PixelFormat::Bgra8Straight).unwrap();
        // top row: semi-transparent red + opaque green
        // bottom row: fully transparent + opaque blue
        let bytes = img.as_bytes_mut();
        bytes[0..4].copy_from_slice(&[0, 0, 200, 128]);
        bytes[4..8].copy_from_slice(&[0, 220, 0, 255]);
        bytes[8..12].copy_from_slice(&[0, 0, 0, 0]);
        bytes[12..16].copy_from_slice(&[240, 0, 0, 255]);

        let tmp = std::env::temp_dir().join(format!("t3k_clip_pack_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        // 1) 默认 copyAsDropFile = false：有 PNG + CF_DIB (白底) + CF_DIBV5 (透明通道)，无 CF_HDROP
        assert!(!resolve_copy_as_drop_file_from_cfg(&json!({})));
        assert!(resolve_copy_as_drop_file_from_cfg(&json!({
            "capture": { "copyAsDropFile": true }
        })));
        let pack_no_drop =
            prepare_clipboard_image_pack(&img, None, None, false, &tmp).expect("pack");
        assert!(pack_no_drop.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(pack_no_drop.dibv5_bytes.is_some(), "透明图必须生成 CF_DIBV5");
        assert!(pack_no_drop.hdrop_bytes.is_none());
        assert!(pack_no_drop.drop_file_path.is_none());

        // 校验 CF_DIBV5 头 (124B, 32bpp, BI_BITFIELDS, Bottom-Up) 与 CF_DIB (40B, 24bpp, 白底)
        let dib5 = pack_no_drop.dibv5_bytes.as_ref().unwrap();
        assert_eq!(u32::from_le_bytes(dib5[0..4].try_into().unwrap()), 124);
        assert_eq!(u16::from_le_bytes(dib5[14..16].try_into().unwrap()), 32);
        assert_eq!(u32::from_le_bytes(dib5[16..20].try_into().unwrap()), 3);
        // bottom-up 首行应为原 bottom row 首像素 [0, 0, 0, 0]
        assert_eq!(&dib5[124..128], &[0, 0, 0, 0]);

        let dib = pack_no_drop.dib_bytes.as_ref().unwrap();
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 24);
        // 原 bottom row 首像素 alpha=0 在 24bpp CF_DIB 中合成为纯白 [255, 255, 255]
        assert_eq!(&dib[40..43], &[255, 255, 255]);

        // 2) 开启 copyAsDropFile = true 且复用预编码 PNG：写临时文件并生成双 NULL 终止 UTF-16 CF_HDROP
        let pre_png = pack_no_drop.png_bytes.clone();
        let pack_drop =
            prepare_clipboard_image_pack(&img, Some(&pre_png), None, true, &tmp).expect("drop pack");
        assert_eq!(pack_drop.png_bytes, pre_png, "必须直接复用单遍预编码 PNG");
        let drop_path = pack_drop.drop_file_path.as_ref().expect("temp drop file");
        assert!(drop_path.is_file());
        assert_eq!(std::fs::read(drop_path).unwrap(), pre_png);
        let hdrop = pack_drop.hdrop_bytes.as_ref().expect("CF_HDROP bytes");
        assert_eq!(u32::from_le_bytes(hdrop[0..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(hdrop[16..20].try_into().unwrap()), 1);
        assert_eq!(&hdrop[hdrop.len() - 4..], &[0, 0, 0, 0], "CF_HDROP 必须双 NULL 终止");

        // 3) 若已有已落盘文件，直接复用该文件作为 CF_HDROP，绝不额外落盘临时副本
        let saved_file = tmp.join("existing_saved.png");
        std::fs::write(&saved_file, &pre_png).unwrap();
        let pack_reuse =
            prepare_clipboard_image_pack(&img, Some(&pre_png), Some(&saved_file), true, &tmp)
                .expect("reuse pack");
        assert_eq!(pack_reuse.drop_file_path.as_deref(), Some(saved_file.as_path()));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
