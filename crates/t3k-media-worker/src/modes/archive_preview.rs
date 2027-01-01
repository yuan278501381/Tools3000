//! 压缩包隔离预览与安全解包器 (`ArchivePreview`)。
//!
//! 严格对照原 C++ `src/core/utils/ArchivePreview.cpp` 与 GPUI `ArchiveData` 契约：
//! - 支持 **ZIP / ZIP64**、**TAR**、**TAR.GZ / TGZ / GZ** (`flate2`)、**7z**、**RAR4 / RAR5**
//!   树结构解析与安全解包；
//! - **防 Zip Bomb 双重限制**：条目总数 `<= 4096`、单条解压上限 `64 MiB`、
//!   总解压上限 `256 MiB`、流式读取硬截断及异常膨胀比拦截；
//! - **防路径穿越保护**：严格拒绝 `..`、绝对路径、盘符冒号 (`C:`)、UNC `\\` 与非法字符。

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use flate2::read::{DeflateDecoder, GzDecoder};
use serde::{Deserialize, Serialize};
use t3k_system::fs_atomic::ensure_directory_safe_no_reparse;

pub const MAX_ARCHIVE_ENTRIES: usize = 4096;
pub const MAX_ARCHIVE_SINGLE_ENTRY: u64 = 64 * 1024 * 1024;
pub const MAX_ARCHIVE_TOTAL_UNPACKED: u64 = 256 * 1024 * 1024;
const MAX_ARCHIVE_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CENTRAL_DIR_BYTES: usize = 16 * 1024 * 1024;

/// 压缩包单条文件/目录元信息（1:1 对齐 GPUI `ArchiveEntry`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntryInfo {
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub formatted_size: String,
    pub compressed_size: u64,
    pub encrypted: bool,
    pub modified: String,
}

/// 压缩包检视结构化输出（1:1 对齐 GPUI `ArchiveData`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveInspectResult {
    pub ok: bool,
    pub format: String,
    pub detail_note: String,
    pub encrypted: bool,
    pub truncated: bool,
    pub total_entries: usize,
    pub total_files: usize,
    pub total_folders: usize,
    pub total_uncompressed_bytes: u64,
    pub formatted_uncompressed_size: String,
    pub entries: Vec<ArchiveEntryInfo>,
}

/// 压缩包安全解包结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveExtractResult {
    pub ok: bool,
    pub format: String,
    pub output_dir: String,
    pub extracted_files: Vec<String>,
    pub extracted_count: usize,
    pub skipped_encrypted: usize,
    pub rejected_entries: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn format_bytes_human(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut val = bytes as f64 / 1024.0;
    let mut idx = 0usize;
    while val >= 1024.0 && idx + 1 < units.len() {
        val /= 1024.0;
        idx += 1;
    }
    format!("{val:.1} {}", units[idx])
}

/// 严格校验归档条目相对路径（阻止 `..`、绝对路径、盘符、UNC 与空字节穿越）。
pub fn sanitize_archive_rel_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return None;
    }
    if trimmed.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut rel = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".."
            || seg.contains([':', '*', '?', '"', '<', '>', '|'])
        {
            return None;
        }
        rel.push(seg);
    }
    if rel.as_os_str().is_empty() {
        return None;
    }
    for comp in rel.components() {
        if !matches!(comp, Component::Normal(_)) {
            return None;
        }
    }
    Some(rel)
}

fn normalize_display_entry_path(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    while s.starts_with("./") {
        s = s[2..].to_string();
    }
    s.trim_start_matches('/').to_string()
}

fn read_u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64_le(b: &[u8], off: usize) -> Option<u64> {
    let s = b.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes(s.try_into().ok()?))
}

fn format_dos_datetime(dos_time: u16, dos_date: u16) -> String {
    if dos_date == 0 {
        return "-".to_string();
    }
    let year = 1980 + ((dos_date >> 9) & 0x7F);
    let month = (dos_date >> 5) & 0x0F;
    let day = dos_date & 0x1F;
    let hour = (dos_time >> 11) & 0x1F;
    let minute = (dos_time >> 5) & 0x3F;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return "-".to_string();
    }
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn format_unix_epoch_utc(epoch: u64) -> String {
    if epoch == 0 || epoch > 4_102_444_800 {
        return "-".to_string();
    }
    let secs_of_day = epoch % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let z = (epoch / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

#[derive(Debug, Clone)]
struct ZipCdRecord {
    entry: ArchiveEntryInfo,
    method: u16,
    local_header_offset: u64,
}

fn parse_zip_central_directory(file: &mut File, file_size: u64) -> Option<(Vec<ZipCdRecord>, bool)> {
    if file_size < 22 {
        return None;
    }
    let tail_len = file_size.min(65_557 + 64) as usize;
    let tail_off = file_size - tail_len as u64;
    file.seek(SeekFrom::Start(tail_off)).ok()?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail).ok()?;

    let mut eocd_rel = None;
    for i in (0..=tail_len - 22).rev() {
        if tail[i..i + 4] == [0x50, 0x4B, 0x05, 0x06] {
            eocd_rel = Some(i);
            break;
        }
    }
    let eocd_rel = eocd_rel?;
    let eocd = &tail[eocd_rel..];
    let mut cd_size = read_u32_le(eocd, 12)? as u64;
    let mut cd_offset = read_u32_le(eocd, 16)? as u64;

    // 检查 ZIP64 EOCD Locator (`PK\x06\x07`)
    if (cd_size == u32::MAX as u64 || cd_offset == u32::MAX as u64) && eocd_rel >= 20 {
        let loc = &tail[eocd_rel - 20..eocd_rel];
        if loc[0..4] == [0x50, 0x4B, 0x06, 0x07] {
            let z64_off = read_u64_le(loc, 8)?;
            if z64_off.checked_add(56).is_some_and(|end| end <= file_size) {
                file.seek(SeekFrom::Start(z64_off)).ok()?;
                let mut z64 = [0u8; 56];
                file.read_exact(&mut z64).ok()?;
                if z64[0..4] == [0x50, 0x4B, 0x06, 0x06] {
                    cd_size = read_u64_le(&z64, 40)?;
                    cd_offset = read_u64_le(&z64, 48)?;
                }
            }
        }
    }

    if cd_size > MAX_CENTRAL_DIR_BYTES as u64
        || cd_offset.checked_add(cd_size).is_none_or(|end| end > file_size)
    {
        return None;
    }

    file.seek(SeekFrom::Start(cd_offset)).ok()?;
    let mut cd_buf = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd_buf).ok()?;

    let mut cur = 0usize;
    let mut out = Vec::new();
    let mut truncated = false;
    while cur + 46 <= cd_buf.len() {
        if cd_buf[cur..cur + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        let flags = read_u16_le(&cd_buf, cur + 8)?;
        let method = read_u16_le(&cd_buf, cur + 10)?;
        let dos_time = read_u16_le(&cd_buf, cur + 12)?;
        let dos_date = read_u16_le(&cd_buf, cur + 14)?;
        let mut comp_size = read_u32_le(&cd_buf, cur + 20)? as u64;
        let mut uncomp_size = read_u32_le(&cd_buf, cur + 24)? as u64;
        let name_len = read_u16_le(&cd_buf, cur + 28)? as usize;
        let extra_len = read_u16_le(&cd_buf, cur + 30)? as usize;
        let comment_len = read_u16_le(&cd_buf, cur + 32)? as usize;
        let ext_attrs = read_u32_le(&cd_buf, cur + 38)?;
        let mut local_off = read_u32_le(&cd_buf, cur + 42)? as u64;

        let Some(name_start) = cur.checked_add(46) else {
            break;
        };
        let Some(extra_start) = name_start.checked_add(name_len) else {
            break;
        };
        let Some(extra_end) = extra_start.checked_add(extra_len) else {
            break;
        };
        let Some(next) = extra_end.checked_add(comment_len) else {
            break;
        };
        if next > cd_buf.len() {
            break;
        }

        let raw_name = String::from_utf8_lossy(&cd_buf[name_start..extra_start]).into_owned();
        // 解析 ZIP64 extra field (0x0001)
        let extra = &cd_buf[extra_start..extra_end];
        let mut ex = 0usize;
        while ex + 4 <= extra.len() {
            let tag = read_u16_le(extra, ex).unwrap_or(0);
            let sz = read_u16_le(extra, ex + 2).unwrap_or(0) as usize;
            let body = extra.get(ex + 4..ex + 4 + sz);
            if tag == 0x0001
                && let Some(b) = body
            {
                let mut pos = 0usize;
                if uncomp_size == u32::MAX as u64 && pos + 8 <= b.len() {
                    uncomp_size = read_u64_le(b, pos).unwrap_or(uncomp_size);
                    pos += 8;
                }
                if comp_size == u32::MAX as u64 && pos + 8 <= b.len() {
                    comp_size = read_u64_le(b, pos).unwrap_or(comp_size);
                    pos += 8;
                }
                if local_off == u32::MAX as u64 && pos + 8 <= b.len() {
                    local_off = read_u64_le(b, pos).unwrap_or(local_off);
                }
            }
            ex = ex + 4 + sz;
        }

        cur = next;
        let is_dir = raw_name.ends_with('/') || raw_name.ends_with('\\') || (ext_attrs & 0x10) != 0;
        let clean_name = normalize_display_entry_path(&raw_name);
        if clean_name.is_empty() {
            continue;
        }
        if out.len() >= MAX_ARCHIVE_ENTRIES {
            truncated = true;
            break;
        }

        out.push(ZipCdRecord {
            entry: ArchiveEntryInfo {
                path: clean_name,
                is_directory: is_dir,
                size: uncomp_size,
                formatted_size: if is_dir {
                    "-".to_string()
                } else {
                    format_bytes_human(uncomp_size)
                },
                compressed_size: comp_size,
                encrypted: (flags & 0x0001) != 0,
                modified: format_dos_datetime(dos_time, dos_date),
            },
            method,
            local_header_offset: local_off,
        });
    }

    Some((out, truncated))
}

fn parse_tar_octal(bytes: &[u8]) -> u64 {
    let s = std::str::from_utf8(bytes)
        .unwrap_or("")
        .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if s.is_empty() {
        return 0;
    }
    u64::from_str_radix(s, 8).unwrap_or(0)
}

fn parse_tar_stream<R: Read>(mut reader: R, format_label: &str) -> Option<ArchiveInspectResult> {
    let mut res = ArchiveInspectResult {
        format: format_label.to_string(),
        ..Default::default()
    };
    let mut hdr = [0u8; 512];
    let mut long_name: Option<String> = None;

    while let Ok(()) = reader.read_exact(&mut hdr) {
        if hdr.iter().all(|&b| b == 0) {
            break;
        }

        // 校验 ustar / GNU tar checksum
        let stored_sum = parse_tar_octal(&hdr[148..156]);
        let mut calc_sum = 0u64;
        for (i, &b) in hdr.iter().enumerate() {
            calc_sum += if (148..156).contains(&i) { b' ' as u64 } else { b as u64 };
        }
        if stored_sum == 0 || calc_sum != stored_sum {
            if res.total_entries == 0 {
                return None;
            }
            break;
        }

        let size = parse_tar_octal(&hdr[124..136]);
        let mtime = parse_tar_octal(&hdr[136..148]);
        let typeflag = hdr[156];

        if typeflag == b'L' && size > 0 && size <= 16 * 1024 {
            let mut lbuf = vec![0u8; size as usize];
            if reader.read_exact(&mut lbuf).is_ok() {
                long_name = Some(
                    String::from_utf8_lossy(&lbuf)
                        .trim_end_matches('\0')
                        .to_string(),
                );
            }
            let pad = (512 - (size % 512)) % 512;
            if pad > 0 {
                let mut skip = [0u8; 512];
                let _ = reader.read_exact(&mut skip[..pad as usize]);
            }
            continue;
        }

        let name_raw = String::from_utf8_lossy(&hdr[0..100])
            .trim_end_matches('\0')
            .to_string();
        let prefix = String::from_utf8_lossy(&hdr[345..500])
            .trim_end_matches('\0')
            .to_string();
        let full_name = if let Some(ln) = long_name.take() {
            ln
        } else if !prefix.is_empty() && !name_raw.is_empty() {
            format!("{prefix}/{name_raw}")
        } else {
            name_raw
        };

        if size > MAX_ARCHIVE_TOTAL_UNPACKED {
            res.truncated = true;
            break;
        }
        let blocks = size.div_ceil(512);
        let Some(skip_bytes) = blocks.checked_mul(512) else {
            res.truncated = true;
            break;
        };
        if skip_bytes > MAX_ARCHIVE_TOTAL_UNPACKED {
            res.truncated = true;
            break;
        }
        if skip_bytes > 0 {
            let mut taken = (&mut reader).take(skip_bytes);
            if std::io::copy(&mut taken, &mut std::io::sink()).is_err() {
                break;
            }
        }

        if matches!(typeflag, b'x' | b'g') {
            continue;
        }

        let is_dir = typeflag == b'5' || full_name.ends_with('/');
        let clean = normalize_display_entry_path(&full_name);
        if clean.is_empty() {
            continue;
        }
        res.total_entries += 1;
        if is_dir {
            res.total_folders += 1;
        } else {
            res.total_files += 1;
            res.total_uncompressed_bytes = res.total_uncompressed_bytes.saturating_add(size);
        }

        if res.entries.len() < MAX_ARCHIVE_ENTRIES {
            res.entries.push(ArchiveEntryInfo {
                path: clean,
                is_directory: is_dir,
                size,
                formatted_size: if is_dir { "-".to_string() } else { format_bytes_human(size) },
                compressed_size: size,
                encrypted: false,
                modified: format_unix_epoch_utc(mtime),
            });
        } else {
            res.truncated = true;
            break;
        }
    }

    if res.total_entries > 0 {
        res.ok = true;
        res.formatted_uncompressed_size = format_bytes_human(res.total_uncompressed_bytes);
        Some(res)
    } else {
        None
    }
}

fn read_rar_vint(buf: &[u8], cur: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    for _ in 0..10 {
        let b = *buf.get(*cur)?;
        *cur += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift += 7;
    }
    None
}

fn inspect_rar4_bytes(buf: &[u8]) -> Option<ArchiveInspectResult> {
    if buf.len() < 14 || &buf[0..7] != b"Rar!\x1A\x07\x00" {
        return None;
    }
    let mut res = ArchiveInspectResult {
        format: "RAR4".to_string(),
        detail_note: "RAR4".to_string(),
        ..Default::default()
    };
    let mut cur = 7usize;
    while cur + 7 <= buf.len() {
        let head_type = buf[cur + 2];
        let head_flags = read_u16_le(buf, cur + 3)?;
        let head_size = read_u16_le(buf, cur + 5)? as usize;
        if head_size < 7 || cur + head_size > buf.len() {
            break;
        }
        let add_size = if (head_flags & 0x8000) != 0 && cur + 11 <= buf.len() {
            read_u32_le(buf, cur + 7).unwrap_or(0) as u64
        } else {
            0
        };

        if head_type == 0x73 && (head_flags & 0x0080) != 0 {
            // Archive header encrypted
            res.encrypted = true;
            res.detail_note = "RAR4 (加密文件头)".to_string();
            break;
        }
        if head_type == 0x74 && cur + 32 <= cur + head_size {
            let pack_low = read_u32_le(buf, cur + 7).unwrap_or(0) as u64;
            let unp_low = read_u32_le(buf, cur + 11).unwrap_or(0) as u64;
            let name_size = read_u16_le(buf, cur + 26).unwrap_or(0) as usize;
            let mut name_off = cur + 32;
            let mut pack_high = 0u64;
            let mut unp_high = 0u64;
            if (head_flags & 0x0100) != 0 && name_off + 8 <= cur + head_size {
                pack_high = read_u32_le(buf, name_off).unwrap_or(0) as u64;
                unp_high = read_u32_le(buf, name_off + 4).unwrap_or(0) as u64;
                name_off += 8;
            }
            let pack_sz = (pack_high << 32) | pack_low;
            let unp_sz = (unp_high << 32) | unp_low;
            let is_dir = (head_flags & 0x00E0) == 0x00E0;
            let is_enc = (head_flags & 0x0004) != 0;
            if is_enc {
                res.encrypted = true;
            }
            if name_off + name_size <= cur + head_size {
                let raw_name = &buf[name_off..name_off + name_size];
                let clean_slice = raw_name.split(|&b| b == 0).next().unwrap_or(raw_name);
                let name = normalize_display_entry_path(&String::from_utf8_lossy(clean_slice));
                if !name.is_empty() {
                    res.total_entries += 1;
                    if is_dir {
                        res.total_folders += 1;
                    } else {
                        res.total_files += 1;
                        res.total_uncompressed_bytes =
                            res.total_uncompressed_bytes.saturating_add(unp_sz);
                    }
                    if res.entries.len() < MAX_ARCHIVE_ENTRIES {
                        res.entries.push(ArchiveEntryInfo {
                            path: name,
                            is_directory: is_dir,
                            size: unp_sz,
                            formatted_size: if is_dir {
                                "-".to_string()
                            } else {
                                format_bytes_human(unp_sz)
                            },
                            compressed_size: pack_sz,
                            encrypted: is_enc,
                            modified: "-".to_string(),
                        });
                    } else {
                        res.truncated = true;
                    }
                }
            }
            let jump = (head_size as u64).saturating_add(pack_sz);
            cur = cur.saturating_add(jump.min(buf.len() as u64) as usize);
            continue;
        }
        if head_type == 0x7B {
            break;
        }
        cur = cur.saturating_add((head_size as u64 + add_size).min(buf.len() as u64) as usize);
    }

    res.formatted_uncompressed_size = format_bytes_human(res.total_uncompressed_bytes);
    res.ok = res.total_entries > 0 || res.encrypted;
    Some(res)
}

fn inspect_rar5_bytes(buf: &[u8]) -> Option<ArchiveInspectResult> {
    if buf.len() < 15 || &buf[0..8] != b"Rar!\x1A\x07\x01\x00" {
        return None;
    }
    let mut res = ArchiveInspectResult {
        format: "RAR5".to_string(),
        detail_note: "RAR5".to_string(),
        ..Default::default()
    };
    let mut cur = 8usize;
    while cur + 6 <= buf.len() {
        let mut p = cur + 4; // skip CRC32
        let Some(hdr_size) = read_rar_vint(buf, &mut p) else {
            break;
        };
        let hdr_start = p;
        let hdr_end = hdr_start.saturating_add(hdr_size as usize);
        if hdr_end > buf.len() || hdr_size == 0 {
            break;
        }
        let Some(hdr_type) = read_rar_vint(buf, &mut p) else {
            break;
        };
        let Some(hdr_flags) = read_rar_vint(buf, &mut p) else {
            break;
        };
        if (hdr_flags & 0x0001) != 0 {
            let _extra_size = read_rar_vint(buf, &mut p);
        }
        let data_size = if (hdr_flags & 0x0002) != 0 {
            read_rar_vint(buf, &mut p).unwrap_or(0)
        } else {
            0
        };

        if hdr_type == 4 {
            // Archive encryption header
            res.encrypted = true;
            res.detail_note = "RAR5 (加密文件头)".to_string();
            break;
        }
        if hdr_type == 2 {
            // File header
            let file_flags = read_rar_vint(buf, &mut p).unwrap_or(0);
            let unp_size = read_rar_vint(buf, &mut p).unwrap_or(0);
            let _attrs = read_rar_vint(buf, &mut p).unwrap_or(0);
            let mtime = if (file_flags & 0x0002) != 0 && p + 4 <= hdr_end {
                let t = read_u32_le(buf, p).unwrap_or(0) as u64;
                p += 4;
                t
            } else {
                0
            };
            if (file_flags & 0x0004) != 0 {
                p = p.saturating_add(4); // CRC32
            }
            let _comp_info = read_rar_vint(buf, &mut p);
            let _host_os = read_rar_vint(buf, &mut p);
            let name_len = read_rar_vint(buf, &mut p).unwrap_or(0) as usize;
            if p + name_len <= hdr_end {
                let name = normalize_display_entry_path(
                    &String::from_utf8_lossy(&buf[p..p + name_len]),
                );
                let is_dir = (file_flags & 0x0001) != 0;
                if !name.is_empty() {
                    res.total_entries += 1;
                    if is_dir {
                        res.total_folders += 1;
                    } else {
                        res.total_files += 1;
                        res.total_uncompressed_bytes =
                            res.total_uncompressed_bytes.saturating_add(unp_size);
                    }
                    if res.entries.len() < MAX_ARCHIVE_ENTRIES {
                        res.entries.push(ArchiveEntryInfo {
                            path: name,
                            is_directory: is_dir,
                            size: unp_size,
                            formatted_size: if is_dir {
                                "-".to_string()
                            } else {
                                format_bytes_human(unp_size)
                            },
                            compressed_size: data_size,
                            encrypted: false,
                            modified: format_unix_epoch_utc(mtime),
                        });
                    } else {
                        res.truncated = true;
                    }
                }
            }
        }
        if hdr_type == 5 {
            break; // End of archive
        }
        cur = hdr_end.saturating_add(data_size.min(buf.len() as u64) as usize);
    }

    res.formatted_uncompressed_size = format_bytes_human(res.total_uncompressed_bytes);
    res.ok = res.total_entries > 0 || res.encrypted;
    Some(res)
}

fn read_7z_u64(buf: &[u8], cur: &mut usize) -> Option<u64> {
    let first = *buf.get(*cur)?;
    *cur += 1;
    let mut mask = 0x80u8;
    let mut value = 0u64;
    for i in 0..8 {
        if (first & mask) == 0 {
            let high = (first & (mask - 1)) as u64;
            return Some(value | (high << (8 * i)));
        }
        let next = *buf.get(*cur)? as u64;
        *cur += 1;
        value |= next << (8 * i);
        mask >>= 1;
    }
    Some(value)
}

fn inspect_7z_header(buf: &[u8]) -> Option<ArchiveInspectResult> {
    if buf.len() < 32 || buf[0..6] != [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
        return None;
    }
    let major = buf[6];
    let minor = buf[7];
    let mut res = ArchiveInspectResult {
        format: "7Z".to_string(),
        detail_note: format!("7z v{major}.{minor}"),
        ..Default::default()
    };

    let next_off = read_u64_le(buf, 12)? as usize;
    let next_sz = read_u64_le(buf, 20)? as usize;
    let hdr_start = 32usize.saturating_add(next_off);
    if next_sz == 0 || hdr_start.saturating_add(next_sz) > buf.len() {
        return Some(res);
    }
    let hdr = &buf[hdr_start..hdr_start + next_sz];
    if hdr.first() == Some(&0x17) {
        // kEncodedHeader：头部被 LZMA/AES 压缩或加密，Windows 上可尝试 tar.exe 列举
        res.detail_note = format!("7z v{major}.{minor} (编码/加密头)");
        return Some(res);
    }
    if hdr.first() != Some(&0x01) {
        return Some(res);
    }

    // 解析未压缩 kHeader -> kFilesInfo (0x05) -> kName (0x11)
    let mut p = 1usize;
    while p < hdr.len() {
        let tag = hdr[p];
        p += 1;
        if tag == 0x00 {
            break;
        }
        if tag == 0x05 {
            let Some(num_files) = read_7z_u64(hdr, &mut p) else {
                break;
            };
            let count = (num_files as usize).min(MAX_ARCHIVE_ENTRIES);
            let mut names = Vec::new();
            let mut empty_streams = vec![false; count];

            while p < hdr.len() {
                let prop = hdr[p];
                p += 1;
                if prop == 0x00 {
                    break;
                }
                let Some(prop_sz) = read_7z_u64(hdr, &mut p) else {
                    break;
                };
                let prop_end = p.saturating_add(prop_sz as usize).min(hdr.len());
                let body = &hdr[p..prop_end];
                if prop == 0x0E && !body.is_empty() {
                    // kEmptyStream bitmask
                    for (idx, flag) in empty_streams.iter_mut().enumerate() {
                        let byte_i = idx / 8;
                        let bit_i = 7 - (idx % 8);
                        if byte_i < body.len() {
                            *flag = ((body[byte_i] >> bit_i) & 1) != 0;
                        }
                    }
                } else if prop == 0x11 && body.len() >= 2 {
                    // kName (external byte + UTF-16LE NUL-separated)
                    let mut u_cur = 1usize;
                    let mut units = Vec::new();
                    while u_cur + 2 <= body.len() && names.len() < count {
                        let ch = u16::from_le_bytes([body[u_cur], body[u_cur + 1]]);
                        u_cur += 2;
                        if ch == 0 {
                            names.push(normalize_display_entry_path(&String::from_utf16_lossy(
                                &units,
                            )));
                            units.clear();
                        } else {
                            units.push(ch);
                        }
                    }
                }
                p = prop_end;
            }

            for (idx, name) in names.into_iter().enumerate() {
                if name.is_empty() {
                    continue;
                }
                let is_dir = *empty_streams.get(idx).unwrap_or(&false);
                res.total_entries += 1;
                if is_dir {
                    res.total_folders += 1;
                } else {
                    res.total_files += 1;
                }
                res.entries.push(ArchiveEntryInfo {
                    path: name,
                    is_directory: is_dir,
                    size: 0,
                    formatted_size: if is_dir { "-".to_string() } else { "0 B".to_string() },
                    compressed_size: 0,
                    encrypted: false,
                    modified: "-".to_string(),
                });
            }
            res.ok = res.total_entries > 0;
            res.formatted_uncompressed_size = format_bytes_human(res.total_uncompressed_bytes);
            return Some(res);
        }
    }
    Some(res)
}

#[cfg(windows)]
fn try_inspect_via_system_tar(path: &Path, mut out: ArchiveInspectResult) -> ArchiveInspectResult {
    let sys_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let tar_exe = PathBuf::from(sys_root).join("System32").join("tar.exe");
    if !tar_exe.is_file() {
        return out;
    }
    let Ok(output) = std::process::Command::new(&tar_exe)
        .arg("-tf")
        .arg(path)
        .output()
    else {
        return out;
    };
    if !output.status.success() {
        return out;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let raw = line.trim();
        if raw.is_empty() {
            continue;
        }
        let is_dir = raw.ends_with('/') || raw.ends_with('\\');
        let clean = normalize_display_entry_path(raw);
        if clean.is_empty() {
            continue;
        }
        out.total_entries += 1;
        if is_dir {
            out.total_folders += 1;
        } else {
            out.total_files += 1;
        }
        if out.entries.len() < MAX_ARCHIVE_ENTRIES {
            out.entries.push(ArchiveEntryInfo {
                path: clean,
                is_directory: is_dir,
                size: 0,
                formatted_size: "-".to_string(),
                compressed_size: 0,
                encrypted: false,
                modified: "-".to_string(),
            });
        } else {
            out.truncated = true;
            break;
        }
    }
    if out.total_entries > 0 {
        out.ok = true;
        out.detail_note = "Windows libarchive".to_string();
    }
    out
}

/// 检视压缩包树结构与元数据（支持 ZIP/ZIP64、TAR、TAR.GZ、GZ、7z、RAR4/RAR5）。
pub fn inspect_archive(path: &Path) -> ArchiveInspectResult {
    let mut result = ArchiveInspectResult {
        format: "ARCHIVE".to_string(),
        formatted_uncompressed_size: "0 B".to_string(),
        ..Default::default()
    };

    let Ok(mut file) = File::open(path) else {
        return result;
    };
    let Ok(file_size) = file.metadata().map(|m| m.len()) else {
        return result;
    };
    if file_size == 0 || file_size > MAX_ARCHIVE_FILE_BYTES {
        return result;
    }

    let mut magic = [0u8; 16];
    let magic_n = file.read(&mut magic).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(0));

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let lower_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let is_zip = matches!(
        ext.as_str(),
        "zip" | "jar" | "apk" | "whl" | "nupkg" | "vsix" | "xpi" | "epub"
    ) || (magic_n >= 4 && magic[0] == b'P' && magic[1] == b'K' && (magic[2] == 3 || magic[2] == 5));

    if is_zip {
        result.format = match ext.as_str() {
            "jar" => "JAR",
            "apk" => "APK",
            "whl" => "WHL",
            "nupkg" => "NUPKG",
            _ => "ZIP",
        }
        .to_string();
        if let Some((records, truncated)) = parse_zip_central_directory(&mut file, file_size) {
            result.ok = true;
            result.truncated = truncated;
            result.total_entries = records.len();
            for rec in records {
                if rec.entry.encrypted {
                    result.encrypted = true;
                }
                if rec.entry.is_directory {
                    result.total_folders += 1;
                } else {
                    result.total_files += 1;
                    result.total_uncompressed_bytes = result
                        .total_uncompressed_bytes
                        .saturating_add(rec.entry.size);
                }
                result.entries.push(rec.entry);
            }
            result.formatted_uncompressed_size =
                format_bytes_human(result.total_uncompressed_bytes);
            return result;
        }
    }

    if ext == "tar" {
        let _ = file.seek(SeekFrom::Start(0));
        if let Some(tar_res) = parse_tar_stream(&mut file, "TAR") {
            return tar_res;
        }
    }

    if ext == "tgz" || lower_name.ends_with(".tar.gz") || (magic_n >= 2 && magic[0] == 0x1F && magic[1] == 0x8B) {
        let _ = file.seek(SeekFrom::Start(0));
        let gz = GzDecoder::new(&mut file).take(MAX_ARCHIVE_TOTAL_UNPACKED + 1024);
        if let Some(tar_res) = parse_tar_stream(gz, "TAR.GZ") {
            return tar_res;
        }
        if ext == "gz" {
            let inner = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("payload")
                .to_string();
            result.ok = true;
            result.format = "GZ".to_string();
            result.total_entries = 1;
            result.total_files = 1;
            result.entries.push(ArchiveEntryInfo {
                path: inner,
                is_directory: false,
                size: file_size,
                formatted_size: format_bytes_human(file_size),
                compressed_size: file_size,
                encrypted: false,
                modified: "-".to_string(),
            });
            return result;
        }
    }

    if ext == "7z" || (magic_n >= 6 && magic[0..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        let _ = file.seek(SeekFrom::Start(0));
        let mut buf = Vec::new();
        if std::io::Read::by_ref(&mut file)
            .take(32 * 1024 * 1024)
            .read_to_end(&mut buf)
            .is_ok()
            && let Some(r7z) = inspect_7z_header(&buf)
        {
            if r7z.ok {
                return r7z;
            }
            result = r7z;
        }
    } else if ext == "rar" || (magic_n >= 6 && &magic[0..6] == b"Rar!\x1A\x07") {
        let _ = file.seek(SeekFrom::Start(0));
        let mut buf = Vec::new();
        if std::io::Read::by_ref(&mut file)
            .take(32 * 1024 * 1024)
            .read_to_end(&mut buf)
            .is_ok()
        {
            if let Some(r5) = inspect_rar5_bytes(&buf) {
                if r5.ok {
                    return r5;
                }
                result = r5;
            } else if let Some(r4) = inspect_rar4_bytes(&buf) {
                if r4.ok {
                    return r4;
                }
                result = r4;
            }
        }
    }

    #[cfg(windows)]
    {
        try_inspect_via_system_tar(path, result)
    }
    #[cfg(not(windows))]
    {
        result
    }
}

/// 安全解包压缩包到目标目录（严格拦截 Zip Bomb、路径穿越与符号链接）。
pub fn extract_archive_safe(
    archive_path: &Path,
    output_dir: &Path,
    single_entry_filter: Option<&str>,
) -> ArchiveExtractResult {
    let mut res = ArchiveExtractResult {
        output_dir: output_dir.to_string_lossy().into_owned(),
        ..Default::default()
    };

    if let Err(e) = ensure_directory_safe_no_reparse(output_dir) {
        res.error = Some(format!("创建解压目录失败: {e}"));
        return res;
    }

    let Ok(mut file) = File::open(archive_path) else {
        res.error = Some("无法打开压缩包文件".to_string());
        return res;
    };
    let Ok(file_size) = file.metadata().map(|m| m.len()) else {
        res.error = Some("无法读取压缩包大小".to_string());
        return res;
    };
    if file_size > MAX_ARCHIVE_FILE_BYTES {
        res.error = Some("压缩包体积超过安全限制".to_string());
        return res;
    }

    let mut magic = [0u8; 8];
    let magic_n = file.read(&mut magic).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(0));
    let ext = archive_path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let is_zip = matches!(
        ext.as_str(),
        "zip" | "jar" | "apk" | "whl" | "nupkg" | "vsix" | "xpi" | "epub"
    ) || (magic_n >= 4 && magic[0] == b'P' && magic[1] == b'K' && (magic[2] == 3 || magic[2] == 5));

    let filter_norm = single_entry_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_display_entry_path);

    if is_zip {
        res.format = "ZIP".to_string();
        let Some((records, _)) = parse_zip_central_directory(&mut file, file_size) else {
            res.error = Some("ZIP 中央目录解析失败".to_string());
            return res;
        };
        let mut total_written = 0u64;
        for rec in records {
            if let Some(ref f) = filter_norm
                && !rec.entry.path.eq_ignore_ascii_case(f)
            {
                continue;
            }
            if rec.entry.encrypted {
                res.skipped_encrypted += 1;
                res.rejected_entries += 1;
                continue;
            }
            if rec.entry.size > MAX_ARCHIVE_SINGLE_ENTRY
                || total_written.saturating_add(rec.entry.size) > MAX_ARCHIVE_TOTAL_UNPACKED
            {
                res.error = Some("触发 Zip Bomb 安全上限拦截".to_string());
                return res;
            }
            if rec.entry.compressed_size > 0
                && rec.entry.size > rec.entry.compressed_size.saturating_mul(200)
                && rec.entry.size > 10 * 1024 * 1024
            {
                res.error = Some("检测到异常压缩膨胀比 (Zip Bomb)，已中止解压".to_string());
                return res;
            }

            let Some(rel) = sanitize_archive_rel_path(&rec.entry.path) else {
                res.rejected_entries += 1;
                continue;
            };
            let dst_path = output_dir.join(&rel);
            if rec.entry.is_directory {
                let _ = ensure_directory_safe_no_reparse(&dst_path);
                continue;
            }
            if let Some(parent) = dst_path.parent()
                && ensure_directory_safe_no_reparse(parent).is_err()
            {
                res.rejected_entries += 1;
                continue;
            }

            // 读取本地文件头
            let loff = rec.local_header_offset;
            if loff.checked_add(30).is_none_or(|end| end > file_size)
                || file.seek(SeekFrom::Start(loff)).is_err()
            {
                res.rejected_entries += 1;
                continue;
            }
            let mut lhdr = [0u8; 30];
            if file.read_exact(&mut lhdr).is_err() || lhdr[0..4] != [0x50, 0x4B, 0x03, 0x04] {
                res.rejected_entries += 1;
                continue;
            }
            let l_name_len = read_u16_le(&lhdr, 26).unwrap_or(0) as u64;
            let l_extra_len = read_u16_le(&lhdr, 28).unwrap_or(0) as u64;
            let Some(data_off) = loff
                .checked_add(30)
                .and_then(|v| v.checked_add(l_name_len))
                .and_then(|v| v.checked_add(l_extra_len))
            else {
                res.rejected_entries += 1;
                continue;
            };
            if data_off
                .checked_add(rec.entry.compressed_size)
                .is_none_or(|end| end > file_size)
                || file.seek(SeekFrom::Start(data_off)).is_err()
            {
                res.rejected_entries += 1;
                continue;
            }

            let comp_limit = rec.entry.compressed_size.min(MAX_ARCHIVE_SINGLE_ENTRY);
            let mut comp_reader = (&mut file).take(comp_limit);

            let write_res: Result<u64, String> = if rec.method == 0 {
                (|| -> Result<u64, String> {
                    let mut out_f = File::create(&dst_path).map_err(|e| e.to_string())?;
                    let mut limited = (&mut comp_reader).take(MAX_ARCHIVE_SINGLE_ENTRY + 1);
                    let n = std::io::copy(&mut limited, &mut out_f).map_err(|e| e.to_string())?;
                    if n > MAX_ARCHIVE_SINGLE_ENTRY {
                        let _ = fs::remove_file(&dst_path);
                        Err("单文件解压超限".to_string())
                    } else {
                        Ok(n)
                    }
                })()
            } else if rec.method == 8 {
                (|| -> Result<u64, String> {
                    let mut out_f = File::create(&dst_path).map_err(|e| e.to_string())?;
                    let dec = DeflateDecoder::new(&mut comp_reader);
                    let mut limited = dec.take(MAX_ARCHIVE_SINGLE_ENTRY + 1);
                    let n = std::io::copy(&mut limited, &mut out_f).map_err(|e| e.to_string())?;
                    if n > MAX_ARCHIVE_SINGLE_ENTRY {
                        let _ = fs::remove_file(&dst_path);
                        Err("Deflate 解压触发 Zip Bomb 限制".to_string())
                    } else {
                        Ok(n)
                    }
                })()
            } else {
                res.rejected_entries += 1;
                continue;
            };

            match write_res {
                Ok(n) => {
                    total_written = total_written.saturating_add(n);
                    if total_written > MAX_ARCHIVE_TOTAL_UNPACKED {
                        let _ = fs::remove_file(&dst_path);
                        res.error = Some("总解压体积触发安全上限拦截".to_string());
                        return res;
                    }
                    res.extracted_files.push(dst_path.to_string_lossy().into_owned());
                    res.extracted_count += 1;
                }
                Err(e) => {
                    res.error = Some(e);
                    return res;
                }
            }
        }
        res.ok = true;
        return res;
    }

    // TAR / TAR.GZ 安全提取
    let is_tgz = ext == "tgz"
        || archive_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".tar.gz"))
        || (magic_n >= 2 && magic[0] == 0x1F && magic[1] == 0x8B);
    if ext == "tar" || is_tgz {
        res.format = if is_tgz { "TAR.GZ" } else { "TAR" }.to_string();
        let _ = file.seek(SeekFrom::Start(0));
        let mut reader: Box<dyn Read> = if is_tgz {
            Box::new(GzDecoder::new(file).take(MAX_ARCHIVE_TOTAL_UNPACKED + 1024))
        } else {
            Box::new(file.take(MAX_ARCHIVE_TOTAL_UNPACKED + 1024))
        };
        let mut hdr = [0u8; 512];
        let mut total_written = 0u64;
        let mut count = 0usize;
        while reader.read_exact(&mut hdr).is_ok() {
            if hdr.iter().all(|&b| b == 0) {
                break;
            }
            let size = parse_tar_octal(&hdr[124..136]);
            let typeflag = hdr[156];
            let name_raw = String::from_utf8_lossy(&hdr[0..100])
                .trim_end_matches('\0')
                .to_string();
            let prefix = String::from_utf8_lossy(&hdr[345..500])
                .trim_end_matches('\0')
                .to_string();
            let full_name = if !prefix.is_empty() && !name_raw.is_empty() {
                format!("{prefix}/{name_raw}")
            } else {
                name_raw
            };
            if count >= MAX_ARCHIVE_ENTRIES
                || size > MAX_ARCHIVE_SINGLE_ENTRY
                || total_written
                    .checked_add(size)
                    .is_none_or(|t| t > MAX_ARCHIVE_TOTAL_UNPACKED)
            {
                res.error = Some("触发 TAR 安全解压上限".to_string());
                return res;
            }
            let blocks = size.div_ceil(512);
            let pad = blocks * 512 - size;
            count += 1;

            let matches_filter = filter_norm
                .as_ref()
                .is_none_or(|f| normalize_display_entry_path(&full_name).eq_ignore_ascii_case(f));

            if typeflag == b'5' {
                if let Some(rel) = sanitize_archive_rel_path(&full_name) {
                    let _ = ensure_directory_safe_no_reparse(&output_dir.join(rel));
                }
            } else if matches!(typeflag, b'0' | 0) && matches_filter {
                if let Some(rel) = sanitize_archive_rel_path(&full_name) {
                    let dst = output_dir.join(rel);
                    if let Some(p) = dst.parent() {
                        let _ = ensure_directory_safe_no_reparse(p);
                    }
                    if let Ok(mut out_f) = File::create(&dst) {
                        let mut data_take = (&mut reader).take(size);
                        if std::io::copy(&mut data_take, &mut out_f).is_ok() {
                            let _ = out_f.flush();
                            total_written = total_written.saturating_add(size);
                            res.extracted_files.push(dst.to_string_lossy().into_owned());
                            res.extracted_count += 1;
                        }
                    }
                } else {
                    res.rejected_entries += 1;
                    let mut skip = (&mut reader).take(size);
                    let _ = std::io::copy(&mut skip, &mut std::io::sink());
                }
            } else {
                let mut skip = (&mut reader).take(size);
                let _ = std::io::copy(&mut skip, &mut std::io::sink());
            }

            if pad > 0 {
                let mut skip_pad = (&mut reader).take(pad);
                let _ = std::io::copy(&mut skip_pad, &mut std::io::sink());
            }
        }
        res.ok = true;
        return res;
    }

    res.error = Some(format!("不支持直接解包格式: {}", ext.to_ascii_uppercase()));
    res
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "t3k_arch_{tag}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut cd = Vec::new();
        for &(name, data) in entries {
            let l_off = buf.len() as u32;
            let nb = name.as_bytes();
            // Local file header
            buf.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
            buf.extend_from_slice(&20u16.to_le_bytes());
            buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8
            buf.extend_from_slice(&0u16.to_le_bytes()); // Stored
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u32.to_le_bytes()); // CRC
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(nb);
            buf.extend_from_slice(data);

            // Central directory header
            cd.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0x0800u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&l_off.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_off = buf.len() as u32;
        let cd_sz = cd.len() as u32;
        buf.extend_from_slice(&cd);
        // EOCD
        buf.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        buf.extend_from_slice(&cd_sz.to_le_bytes());
        buf.extend_from_slice(&cd_off.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf
    }

    fn build_tar_entry(name: &str, data: &[u8]) -> Vec<u8> {
        let mut hdr = [0u8; 512];
        let nb = name.as_bytes();
        let nlen = nb.len().min(100);
        hdr[..nlen].copy_from_slice(&nb[..nlen]);
        hdr[100..108].copy_from_slice(b"0000644\0");
        let sz_str = format!("{:011o}\0", data.len());
        hdr[124..136].copy_from_slice(sz_str.as_bytes());
        hdr[136..148].copy_from_slice(b"14000000000\0");
        hdr[148..156].copy_from_slice(b"        ");
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        let sum: u64 = hdr.iter().map(|&b| b as u64).sum();
        let sum_str = format!("{sum:06o}\0 ");
        hdr[148..156].copy_from_slice(sum_str.as_bytes());

        let mut out = hdr.to_vec();
        out.extend_from_slice(data);
        let rem = data.len() % 512;
        if rem > 0 {
            out.resize(out.len() + (512 - rem), 0);
        }
        out
    }

    #[test]
    fn zip_inspect_and_extract_blocks_traversal_and_zip_bomb() {
        let dir = unique_dir("zip");
        let zip_path = dir.join("test.zip");
        let zip_bytes = build_test_zip(&[
            ("docs/readme.txt", b"hello tools3000"),
            ("../../evil.txt", b"blocked"),
            (r"C:\abs\evil.txt", b"blocked2"),
        ]);
        fs::write(&zip_path, &zip_bytes).unwrap();

        let insp = inspect_archive(&zip_path);
        assert!(insp.ok && insp.format == "ZIP");
        assert_eq!(insp.total_files, 3);

        let out_dir = dir.join("extracted");
        let ext = extract_archive_safe(&zip_path, &out_dir, None);
        assert!(ext.ok);
        assert_eq!(ext.extracted_count, 1);
        assert_eq!(ext.rejected_entries, 2);
        assert_eq!(
            fs::read_to_string(out_dir.join("docs").join("readme.txt")).unwrap(),
            "hello tools3000"
        );
        assert!(!dir.join("evil.txt").exists());

        // Zip Bomb 测试：声明超大单条解压尺寸必须被拒绝
        let bomb_path = dir.join("bomb.zip");
        let mut bomb = build_test_zip(&[("big.bin", b"small")]);
        // 篡改 CD 的 uncomp_size 为 100 MiB (> 64 MiB 上限)
        let cd_pos = bomb.len() - 22 - (46 + 7);
        bomb[cd_pos + 24..cd_pos + 28].copy_from_slice(&(100u32 * 1024 * 1024).to_le_bytes());
        fs::write(&bomb_path, &bomb).unwrap();
        let bomb_ext = extract_archive_safe(&bomb_path, &dir.join("bomb_out"), None);
        assert!(!bomb_ext.ok);
        assert!(bomb_ext.error.is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tar_gz_7z_and_rar5_headers_parse_cleanly() {
        let dir = unique_dir("formats");
        let tgz_path = dir.join("bundle.tar.gz");
        let mut tar_data = build_tar_entry("src/main.rs", b"fn main() {}");
        tar_data.extend_from_slice(&[0u8; 1024]);
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&tar_data).unwrap();
        fs::write(&tgz_path, gz.finish().unwrap()).unwrap();

        let tgz_insp = inspect_archive(&tgz_path);
        assert!(tgz_insp.ok && tgz_insp.format == "TAR.GZ");
        assert_eq!(tgz_insp.entries[0].path, "src/main.rs");

        // 合成 RAR5 加密头识别
        let rar_path = dir.join("secret.rar");
        let mut rar = b"Rar!\x1A\x07\x01\x00".to_vec();
        rar.extend_from_slice(&[0, 0, 0, 0]); // CRC
        rar.push(2); // hdr size = 2
        rar.push(4); // hdr type = 4 (Archive encryption)
        rar.push(0); // flags = 0
        fs::write(&rar_path, &rar).unwrap();
        let rar_insp = inspect_archive(&rar_path);
        assert!(rar_insp.ok && rar_insp.format == "RAR5" && rar_insp.encrypted);

        // 合成 7z 签名头识别
        let s7z_path = dir.join("pack.7z");
        let mut s7z = vec![0u8; 32];
        s7z[0..6].copy_from_slice(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]);
        s7z[6] = 0;
        s7z[7] = 4;
        fs::write(&s7z_path, &s7z).unwrap();
        let s7z_insp = inspect_archive(&s7z_path);
        assert_eq!(s7z_insp.format, "7Z");
        assert!(s7z_insp.detail_note.contains("7z v0.4"));

        // 空白 entry_path 过滤器视为全量解压
        let zip_all_p = dir.join("all.zip");
        fs::write(&zip_all_p, build_test_zip(&[("a.txt", b"1"), ("b.txt", b"2")])).unwrap();
        let all_out = dir.join("all_out");
        let all_res = extract_archive_safe(&zip_all_p, &all_out, Some("   "));
        assert!(all_res.ok);
        assert_eq!(all_res.extracted_count, 2);

        // 畸形 ZIP64 / 溢出 local_header_offset 不得 Panic
        let mut bad_zip = build_test_zip(&[("ok.txt", b"hello")]);
        let cd_pos = bad_zip.len() - 22 - (46 + 6);
        bad_zip[cd_pos + 42..cd_pos + 46].copy_from_slice(&u32::MAX.to_le_bytes());
        // 附加 ZIP64 locator 指向 u64::MAX - 8
        let mut z64_bad = bad_zip[..bad_zip.len() - 22].to_vec();
        z64_bad.extend_from_slice(&[0x50, 0x4B, 0x06, 0x07]);
        z64_bad.extend_from_slice(&0u32.to_le_bytes());
        z64_bad.extend_from_slice(&(u64::MAX - 8).to_le_bytes());
        z64_bad.extend_from_slice(&1u32.to_le_bytes());
        z64_bad.extend_from_slice(&bad_zip[bad_zip.len() - 22..]);
        let bad_zip_p = dir.join("bad_z64.zip");
        fs::write(&bad_zip_p, &z64_bad).unwrap();
        let bad_ext = extract_archive_safe(&bad_zip_p, &dir.join("bad_out"), None);
        assert!(bad_ext.ok);
        assert_eq!(bad_ext.extracted_count, 0);
        assert_eq!(bad_ext.rejected_entries, 1);

        // 畸形超大 TAR 尺寸不 Panic
        let tar_bomb_p = dir.join("huge.tar");
        let mut huge_hdr = build_tar_entry("huge.bin", b"");
        huge_hdr[124..136].copy_from_slice(b"77777777777\0");
        fs::write(&tar_bomb_p, &huge_hdr).unwrap();
        let tar_bomb_ext = extract_archive_safe(&tar_bomb_p, &dir.join("tar_bomb_out"), None);
        assert!(!tar_bomb_ext.ok);
        assert!(tar_bomb_ext.error.is_some());

        let _ = fs::remove_dir_all(&dir);
    }
}
