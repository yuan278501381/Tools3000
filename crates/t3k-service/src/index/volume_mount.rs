//! Windows 卷发现、无盘符目录挂载点解析与 UNC / 外部文件夹路径归一化（SSOT）。
//!
//! 100% 对齐 `src/common/VolumeMountPolicy.h`：
//! - `FindFirstVolumeW` / `FindNextVolumeW` + `GetVolumePathNamesForVolumeNameW` 发现全部本地固定卷；
//! - 同一物理卷兼具盘符与目录挂载点时，盘符优先避免重复索引；
//! - 无独立盘符卷自动选取最短主目录挂载根；自动跳过无挂载路径的 EFI/Recovery 分区。

use std::collections::HashSet;

use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::Storage::FileSystem::{
    FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetLogicalDrives, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW,
    GetVolumePathNamesForVolumeNameW,
};
use windows::core::PCWSTR;

use crate::win_utils::{to_wide_null, utf16_to_string};

pub const DRIVE_UNKNOWN_TYPE: u32 = 0;
pub const DRIVE_NO_ROOT_DIR_TYPE: u32 = 1;
pub const DRIVE_REMOVABLE_TYPE: u32 = 2;
pub const DRIVE_FIXED_TYPE: u32 = 3;
pub const DRIVE_REMOTE_TYPE: u32 = 4;
pub const DRIVE_RAMDISK_TYPE: u32 = 6;

/// 规范化卷身份描述符。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VolumeDescriptor {
    /// 带尾反斜杠的 Volume GUID 路径（如 `\\?\Volume{...}\`）。
    pub volume_guid: String,
    /// `CreateFileW` 打开卷设备句柄使用的路径（如 `\\?\Volume{...}` 或 `\\.\C:`）。
    pub device_path: String,
    /// 规范化逻辑挂载根，始终以单个 `\` 结尾（如 `C:\` 或 `C:\Users\alice\work\`）。
    pub mount_root: String,
    /// 独立盘符 `'A'..='Z'`；无盘符目录挂载卷为 `None`。
    pub drive_letter: Option<char>,
    /// 宿主盘符（盘符卷等于 `drive_letter`，目录挂载卷为 `mount_root[0]`）。
    pub host_drive_letter: Option<char>,
    /// 稳定卷键（盘符卷为 `"C"`，目录挂载卷为小写去尾斜杠路径，外部卷为 `"ext:..."`）。
    pub volume_key: String,
    /// 128-bit Volume GUID 字节表示（与 EASYDB03 预留槽位同构）。
    pub guid_bytes: [u8; 16],
    pub has_guid_bytes: bool,
    pub drive_type: u32,
    pub file_system: String,
    pub volume_label: String,
    pub volume_serial: u32,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl VolumeDescriptor {
    pub fn is_mount_point_volume(&self) -> bool {
        self.drive_letter.is_none() && !self.mount_root.is_empty()
    }
}

#[inline]
pub fn to_upper_ascii_drive(ch: char) -> Option<char> {
    if ch.is_ascii_alphabetic() {
        Some(ch.to_ascii_uppercase())
    } else {
        None
    }
}

/// 规范化本地挂载根路径，剥离 `\\?\`、统一 `\`、折叠连续斜杠，始终以单个 `\` 结尾。
pub fn normalize_mount_root(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix(r"\\.\")) {
        if rest
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("volume{"))
        {
            return None;
        }
        s = rest;
    }
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes[1] != b':' {
        return None;
    }
    let drv = to_upper_ascii_drive(bytes[0] as char)?;

    let mut out = String::with_capacity(s.len() + 2);
    out.push(drv);
    out.push(':');

    let mut prev_slash = false;
    for ch in s[2..].chars() {
        let mapped = if ch == '/' { '\\' } else { ch };
        if mapped == '\\' {
            if !prev_slash {
                out.push('\\');
                prev_slash = true;
            }
        } else {
            if out.len() == 2 {
                // 拒绝类似 "C:work" 的盘符相对路径
                return None;
            }
            out.push(mapped);
            prev_slash = false;
        }
    }
    if out.len() == 2 || !out.ends_with('\\') {
        out.push('\\');
    }
    Some(out)
}

/// 判断规范化后的路径是否为标准盘符根（`X:\`）。
pub fn is_drive_letter_root(normalized_root: &str) -> bool {
    let b = normalized_root.as_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// 展示格式化（`C:\` 保留尾斜杠，目录挂载点去除尾斜杠）。
pub fn format_mount_display_path(normalized_root: &str) -> String {
    if normalized_root.is_empty() {
        return String::new();
    }
    if is_drive_letter_root(normalized_root) {
        return normalized_root.to_string();
    }
    let mut s = normalized_root.to_string();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

/// 生成全局一致稳定卷键。
pub fn make_volume_key(drive_letter: Option<char>, mount_root: &str) -> String {
    if let Some(drv) = drive_letter.and_then(to_upper_ascii_drive) {
        return drv.to_string();
    }
    let Some(norm) = normalize_mount_root(mount_root) else {
        return String::new();
    };
    if is_drive_letter_root(&norm) {
        return norm.chars().next().unwrap_or('C').to_ascii_uppercase().to_string();
    }
    format_mount_display_path(&norm).to_lowercase()
}

pub fn is_drive_letter_volume_key(volume_key: &str) -> bool {
    let b = volume_key.as_bytes();
    b.len() == 1 && b[0].is_ascii_alphabetic()
}

/// 解析用户或配置中的排除卷令牌（支持 `"D"` / `"d:"` / `"D:\"` 与目录挂载路径 `"C:\Users\alice\work"`）。
pub fn normalize_exclude_volume_token(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    if let Some(drv) = to_upper_ascii_drive(bytes[0] as char) {
        if bytes.len() == 1 {
            return Some(drv.to_string());
        }
        if bytes.len() == 2 && matches!(bytes[1], b':' | b'\\' | b'/') {
            return Some(drv.to_string());
        }
        if bytes.len() == 3 && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/') {
            return Some(drv.to_string());
        }
    }
    let norm = normalize_mount_root(s)?;
    if is_drive_letter_root(&norm) {
        return Some(norm.chars().next()?.to_ascii_uppercase().to_string());
    }
    let key = make_volume_key(None, &norm);
    if key.is_empty() { None } else { Some(key) }
}

/// 将 `\\?\Volume{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}\` 解析为 16 字节二进制 GUID。
pub fn parse_volume_guid_bytes(guid_path: &str) -> Option<[u8; 16]> {
    let open = guid_path.find('{')?;
    let close = guid_path.find('}')?;
    if close <= open + 1 {
        return None;
    }
    let hex_part = &guid_path[open + 1..close];
    let mut nibbles = [0u8; 32];
    let mut n = 0usize;
    for b in hex_part.bytes() {
        if b == b'-' {
            continue;
        }
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => 10 + (b - b'a'),
            b'A'..=b'F' => 10 + (b - b'A'),
            _ => return None,
        };
        if n >= 32 {
            return None;
        }
        nibbles[n] = v;
        n += 1;
    }
    if n != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = (nibbles[i * 2] << 4) | nibbles[i * 2 + 1];
    }
    Some(out)
}

pub fn volume_guid_to_device_path(volume_guid: &str) -> String {
    volume_guid.trim_end_matches('\\').to_string()
}

/// Everything 1.5 无重复主挂载路径裁决：盘符优先；无盘符取最短目录挂载点；无挂载点返回 `None`。
pub fn select_primary_mount_path(raw_paths: &[String]) -> Option<(String, Option<char>)> {
    let mut drive_roots = Vec::new();
    let mut dir_mounts = Vec::new();
    for raw in raw_paths {
        if let Some(norm) = normalize_mount_root(raw) {
            if is_drive_letter_root(&norm) {
                drive_roots.push(norm);
            } else {
                dir_mounts.push(norm);
            }
        }
    }
    if !drive_roots.is_empty() {
        drive_roots.sort();
        let primary = drive_roots.remove(0);
        let drv = primary.chars().next().and_then(to_upper_ascii_drive);
        return Some((primary, drv));
    }
    if !dir_mounts.is_empty() {
        dir_mounts.sort_by(|a, b| {
            a.len()
                .cmp(&b.len())
                .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
        });
        return Some((dir_mounts.remove(0), None));
    }
    None
}

/// 判断是否带 `\\?\UNC\` / `\\.\UNC\` 前缀（第 8 字节落在多字节字符中间时 `get` 返回 `None`，不会 panic）。
fn has_verbatim_unc_prefix(s: &str) -> bool {
    s.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(r"\\?\UNC\") || p.eq_ignore_ascii_case(r"\\.\UNC\"))
}

/// 判断是否为 UNC 网络路径。
pub fn is_unc_path(raw: &str) -> bool {
    let s = raw.trim();
    if has_verbatim_unc_prefix(s) {
        return true;
    }
    let b = s.as_bytes();
    if b.len() >= 3 && ((b[0] == b'\\' && b[1] == b'\\') || (b[0] == b'/' && b[1] == b'/')) {
        return !matches!(b[2], b'?' | b'.' | b'\\' | b'/');
    }
    false
}

pub fn is_unc_normalized_root(norm: &str) -> bool {
    let b = norm.as_bytes();
    b.len() >= 5 && b[0] == b'\\' && b[1] == b'\\' && !matches!(b[2], b'\\' | b'?' | b'.')
}

/// 统一规范化网络盘 / UNC / 自定义目录索引根路径（始终以单个 `\` 结尾，拒绝 `.` / `..` 穿越）。
pub fn normalize_folder_root(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if is_unc_path(s) {
        let body = if has_verbatim_unc_prefix(s) {
            &s[8..]
        } else {
            &s[2..]
        };
        let mut parts = Vec::new();
        for seg in body.split(['\\', '/']) {
            if seg.is_empty() {
                continue;
            }
            if seg == "." || seg == ".." {
                return None;
            }
            parts.push(seg);
        }
        if parts.len() < 2 {
            return None;
        }
        let mut out = String::from(r"\\");
        for seg in parts {
            out.push_str(seg);
            out.push('\\');
        }
        return Some(out);
    }

    let norm = normalize_mount_root(s)?;
    for seg in norm[3..].split('\\') {
        if seg == "." || seg == ".." {
            return None;
        }
    }
    Some(norm)
}

pub fn format_folder_display_path(normalized_root: &str) -> String {
    if normalized_root.is_empty() {
        return String::new();
    }
    if is_drive_letter_root(normalized_root) {
        return normalized_root.to_string();
    }
    let mut s = normalized_root.to_string();
    while s.len() > 2 && s.ends_with('\\') {
        s.pop();
    }
    s
}

/// 生成外部文件夹 / 网络盘 / UNC 卷的唯一稳定卷键（固定 `ext:` 前缀）。
pub fn make_external_folder_volume_key(raw_or_norm_root: &str) -> Option<String> {
    let norm = normalize_folder_root(raw_or_norm_root)?;
    let body = if is_drive_letter_root(&norm) {
        format!("{}:", norm.chars().next()?.to_ascii_lowercase())
    } else {
        format_folder_display_path(&norm).to_lowercase()
    };
    Some(format!("ext:{body}"))
}

pub fn is_external_folder_volume_key(volume_key: &str) -> bool {
    volume_key.len() > 4 && volume_key.starts_with("ext:")
}

/// 判断规范化子根是否被规范化父根完全覆盖（大小写不敏感）。
pub fn is_path_within_root(child_norm_root: &str, ancestor_norm_root: &str) -> bool {
    if child_norm_root.is_empty() || ancestor_norm_root.is_empty() {
        return false;
    }
    let c = child_norm_root.to_lowercase();
    let a = ancestor_norm_root.to_lowercase();
    c.starts_with(&a)
}

/// 拆分规范化挂载根为目录段（供前缀目录树匹配使用）。
pub fn split_mount_root_segments(mount_root: &str) -> Vec<String> {
    let Some(norm) = normalize_folder_root(mount_root) else {
        return Vec::new();
    };
    if is_unc_normalized_root(&norm) {
        return norm[2..]
            .split('\\')
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }
    let mut segs = Vec::new();
    if let Some(first) = norm.chars().next() {
        segs.push(first.to_string());
    }
    for seg in norm[3..].split('\\') {
        if !seg.is_empty() {
            segs.push(seg.to_string());
        }
    }
    segs
}

/// 构造传统盘符卷描述符并尝试补齐 Volume GUID。
pub fn make_drive_volume_descriptor(drive_letter: char) -> Option<VolumeDescriptor> {
    let up = to_upper_ascii_drive(drive_letter)?;
    let mount_root = format!("{up}:\\");
    let mut desc = VolumeDescriptor {
        volume_guid: String::new(),
        device_path: format!(r"\\.\{up}:"),
        mount_root: mount_root.clone(),
        drive_letter: Some(up),
        host_drive_letter: Some(up),
        volume_key: up.to_string(),
        guid_bytes: [0u8; 16],
        has_guid_bytes: false,
        drive_type: DRIVE_UNKNOWN_TYPE,
        file_system: String::new(),
        volume_label: String::new(),
        volume_serial: 0,
        total_bytes: 0,
        free_bytes: 0,
    };

    let wide_root = to_wide_null(&mount_root);
    let mut guid_buf = [0u16; 260];
    // SAFETY: wide_root 以 NUL 结尾，guid_buf 容量足够保存 Volume GUID 路径。
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(PCWSTR(wide_root.as_ptr()), &mut guid_buf)
    };
    if ok.is_ok() {
        let guid = utf16_to_string(&guid_buf);
        if !guid.is_empty() {
            desc.device_path = volume_guid_to_device_path(&guid);
            if let Some(bytes) = parse_volume_guid_bytes(&guid) {
                desc.guid_bytes = bytes;
                desc.has_guid_bytes = true;
            }
            desc.volume_guid = guid;
        }
    }
    Some(desc)
}

/// 查询指定 Volume GUID 挂载的全部路径。
pub fn query_volume_mount_paths(volume_guid: &str) -> Vec<String> {
    if volume_guid.is_empty() {
        return Vec::new();
    }
    let wide_guid = to_wide_null(volume_guid);
    let mut buf = vec![0u16; 512];
    let mut needed: u32 = 0;

    // SAFETY: wide_guid 以 NUL 结尾，buf 为有效可写切片。
    let mut res = unsafe {
        GetVolumePathNamesForVolumeNameW(PCWSTR(wide_guid.as_ptr()), Some(&mut buf), &mut needed)
    };
    if res.is_err()
        && unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_MORE_DATA
        && needed > buf.len() as u32
        && needed <= 65_536
    {
        buf.resize((needed as usize) + 2, 0);
        res = unsafe {
            GetVolumePathNamesForVolumeNameW(
                PCWSTR(wide_guid.as_ptr()),
                Some(&mut buf),
                &mut needed,
            )
        };
    }
    if res.is_err() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut start = 0usize;
    while start < buf.len() && buf[start] != 0 {
        let mut end = start;
        while end < buf.len() && buf[end] != 0 {
            end += 1;
        }
        if end > start {
            out.push(String::from_utf16_lossy(&buf[start..end]));
        }
        start = end + 1;
    }
    out
}

/// 填充卷文件系统类型、卷标、序列号与磁盘空间。
pub fn populate_volume_metadata(desc: &mut VolumeDescriptor) {
    let query_root = if !desc.volume_guid.is_empty() {
        &desc.volume_guid
    } else {
        &desc.mount_root
    };
    if query_root.is_empty() {
        return;
    }
    let wide_root = to_wide_null(query_root);
    let mut label_buf = [0u16; 261];
    let mut fs_buf = [0u16; 261];
    let mut serial: u32 = 0;

    // SAFETY: 所有缓冲区均有效且以 NUL 终止。
    let ok = unsafe {
        GetVolumeInformationW(
            PCWSTR(wide_root.as_ptr()),
            Some(&mut label_buf),
            Some(&mut serial),
            None,
            None,
            Some(&mut fs_buf),
        )
    };
    if ok.is_ok() {
        desc.volume_label = utf16_to_string(&label_buf);
        desc.file_system = utf16_to_string(&fs_buf);
        desc.volume_serial = serial;
    }

    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: 输出指针均指向栈上有效 u64。
    let space_ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide_root.as_ptr()),
            Some(&mut free_avail),
            Some(&mut total),
            Some(&mut total_free),
        )
    };
    if space_ok.is_ok() {
        desc.total_bytes = total;
        desc.free_bytes = total_free;
    }
}

/// 枚举本机全部固定卷（传统盘符卷 + 无盘符目录挂载卷）。
pub fn enumerate_local_fixed_volumes(
    isolated_only_drive: Option<char>,
    populate_stats: bool,
    include_drive_letter_fallback: bool,
) -> Vec<VolumeDescriptor> {
    let only_drive = isolated_only_drive.and_then(to_upper_ascii_drive);
    let mut out = Vec::new();
    let mut seen_keys = HashSet::new();
    let mut seen_drives = [false; 26];

    let mut vol_guid_buf = [0u16; 260];
    // SAFETY: vol_guid_buf 为有效可写切片，句柄结束后以 FindVolumeClose 释放。
    if let Ok(h_find) = unsafe { FindFirstVolumeW(&mut vol_guid_buf) } {
        loop {
            let vol_guid = utf16_to_string(&vol_guid_buf);
            let raw_paths = query_volume_mount_paths(&vol_guid);
            if let Some((primary_mount, drive_opt)) = select_primary_mount_path(&raw_paths) {
                let passes_filter = match only_drive {
                    Some(target) => drive_opt == Some(target),
                    None => true,
                };
                if passes_filter {
                    let wide_guid = to_wide_null(&vol_guid);
                    let mut dtype = unsafe { GetDriveTypeW(PCWSTR(wide_guid.as_ptr())) };
                    if dtype == DRIVE_UNKNOWN_TYPE || dtype == DRIVE_NO_ROOT_DIR_TYPE {
                        let wide_mount = to_wide_null(&primary_mount);
                        dtype = unsafe { GetDriveTypeW(PCWSTR(wide_mount.as_ptr())) };
                    }
                    if dtype == DRIVE_FIXED_TYPE {
                        let host_drive = primary_mount.chars().next().and_then(to_upper_ascii_drive);
                        let volume_key = make_volume_key(drive_opt, &primary_mount);
                        if !volume_key.is_empty() && seen_keys.insert(volume_key.clone()) {
                            if let Some(d) = drive_opt {
                                seen_drives[(d as u8 - b'A') as usize] = true;
                            }
                            let parsed_guid = parse_volume_guid_bytes(&vol_guid);
                            let mut desc = VolumeDescriptor {
                                volume_guid: vol_guid.clone(),
                                device_path: volume_guid_to_device_path(&vol_guid),
                                mount_root: primary_mount,
                                drive_letter: drive_opt,
                                host_drive_letter: host_drive,
                                volume_key,
                                guid_bytes: parsed_guid.unwrap_or([0u8; 16]),
                                has_guid_bytes: parsed_guid.is_some(),
                                drive_type: dtype,
                                file_system: String::new(),
                                volume_label: String::new(),
                                volume_serial: 0,
                                total_bytes: 0,
                                free_bytes: 0,
                            };
                            if populate_stats {
                                populate_volume_metadata(&mut desc);
                            }
                            out.push(desc);
                        }
                    }
                }
            }

            vol_guid_buf.fill(0);
            let next = unsafe { FindNextVolumeW(h_find, &mut vol_guid_buf) };
            if next.is_err() {
                break;
            }
        }
        unsafe {
            let _ = FindVolumeClose(h_find);
        }
    }

    if include_drive_letter_fallback {
        // SAFETY: GetLogicalDrives 无副作用。
        let mask = unsafe { GetLogicalDrives() };
        for idx in 0..26u8 {
            let d = (b'A' + idx) as char;
            if let Some(target) = only_drive
                && d != target
            {
                continue;
            }
            if (mask & (1u32 << idx)) == 0 || seen_drives[idx as usize] {
                continue;
            }
            let root = format!("{d}:\\");
            let wide = to_wide_null(&root);
            let dtype = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            if dtype != DRIVE_FIXED_TYPE {
                continue;
            }
            if let Some(mut desc) = make_drive_volume_descriptor(d)
                && !desc.volume_key.is_empty()
                && seen_keys.insert(desc.volume_key.clone())
            {
                desc.drive_type = dtype;
                if populate_stats {
                    populate_volume_metadata(&mut desc);
                }
                out.push(desc);
            }
        }
    }

    out.sort_by(|a, b| {
        a.is_mount_point_volume()
            .cmp(&b.is_mount_point_volume())
            .then_with(|| a.mount_root.to_lowercase().cmp(&b.mount_root.to_lowercase()))
    });
    out
}

/// 枚举本机无盘符固定目录挂载卷。
pub fn enumerate_mount_point_fixed_volumes(populate_stats: bool) -> Vec<VolumeDescriptor> {
    enumerate_local_fixed_volumes(None, populate_stats, false)
        .into_iter()
        .filter(VolumeDescriptor::is_mount_point_volume)
        .collect()
}
