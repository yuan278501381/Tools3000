// ─────────────────────────────────────────────────────────────────────────────
// search/folder_scope.rs — 目录作用域路径规范化、裸粘贴自动提取胶囊与作用域查询合成
// ─────────────────────────────────────────────────────────────────────────────

/// 单次 `extract_leading_existing_dir_scope` 调用最多允许执行的本地固定盘存在性检查次数
const MAX_LOCAL_DIR_PROBES: usize = 6;
/// 自动识别完整本地固定盘路径的合理长度上限（避免异常粘贴超长串在 UI 线程无上限探测）
const MAX_AUTO_SCOPE_PATH_LEN: usize = 260;

#[cfg(windows)]
const DRIVE_FIXED: u32 = 3;
#[cfg(windows)]
const DRIVE_RAMDISK: u32 = 6;

#[cfg(windows)]
unsafe extern "system" {
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
}

/// 仅放行 `DRIVE_FIXED (3)` 与 `DRIVE_RAMDISK (6)`；
/// 严格拒绝 `DRIVE_REMOTE (4)`、`DRIVE_CDROM (5)`、`DRIVE_REMOVABLE (2)`、
/// `DRIVE_NO_ROOT_DIR (1)` 与 `DRIVE_UNKNOWN (0)`。
#[inline]
fn is_drive_type_fast_local(dtype: u32) -> bool {
    #[cfg(windows)]
    {
        dtype == DRIVE_FIXED || dtype == DRIVE_RAMDISK
    }
    #[cfg(not(windows))]
    {
        dtype == 3 || dtype == 6
    }
}

/// 通过轻量 Win32 FFI `GetDriveTypeW` 校验盘符是否属于本机低延迟固定磁盘或内存盘。
/// 对映射网盘、光驱、可移动盘及不存在盘符一律返回 `false`，彻底封堵 UI 主线程同步 I/O 冻结。
fn is_local_fast_fixed_drive_letter(drive_ascii: u8) -> bool {
    if !drive_ascii.is_ascii_alphabetic() {
        return false;
    }
    #[cfg(windows)]
    {
        let upper = drive_ascii.to_ascii_uppercase() as u16;
        let root_utf16: [u16; 4] = [upper, b':' as u16, b'\\' as u16, 0];
        // SAFETY: `root_utf16` 为以 NUL 结尾的 4 元素 UTF-16 栈缓冲区（形如 `"C:\\\0"`）。
        let dtype = unsafe { GetDriveTypeW(root_utf16.as_ptr()) };
        is_drive_type_fast_local(dtype)
    }
    #[cfg(not(windows))]
    {
        let _ = drive_ascii;
        false
    }
}

#[inline]
fn is_drive_path_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
}

#[inline]
fn has_invalid_scope_chars(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '*' | '?' | '<' | '>' | '|' | '"' | '\r' | '\n' | '\t'))
}

/// 规范化本地目录路径或 UNC 目录路径，返回统一反斜杠表示（非根目录去尾斜杠）
pub fn normalize_folder_scope_path(raw: &str) -> Option<String> {
    let mut clean = raw
        .trim()
        .trim_matches('"')
        .replace('/', "\\");
    if clean.is_empty() {
        return None;
    }
    if let Some(stripped) = clean.strip_prefix("\\\\?\\") {
        clean = stripped.to_string();
    }
    let bytes = clean.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()));
    }
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        let mut norm = format!("{}{}", (bytes[0] as char).to_ascii_uppercase(), &clean[1..]);
        while norm.len() > 3 && norm.ends_with('\\') {
            norm.pop();
        }
        if !norm.contains('"') {
            return Some(norm);
        }
    }
    if clean.starts_with("\\\\") && clean.len() >= 5 {
        while clean.len() > 2 && clean.ends_with('\\') {
            clean.pop();
        }
        if !clean.contains('"') {
            return Some(clean);
        }
    }
    None
}

/// 带可注入探针的内部核心实现：保证所有文件系统存在性探测均经过固定盘守卫、长度限制与 6 次硬预算上限，
/// 任何 UNC 路径或非固定盘驱动器绝对零磁盘调用。
fn extract_leading_existing_dir_scope_with_probes<FD, FDir, FExists>(
    input: &str,
    mut is_fast_drive: FD,
    mut is_dir_fn: FDir,
    mut exists_fn: FExists,
) -> Option<(String, String)>
where
    FD: FnMut(u8) -> bool,
    FDir: FnMut(&str) -> bool,
    FExists: FnMut(&str) -> bool,
{
    let leading = input.trim_start();
    if leading.len() < 4 {
        return None;
    }

    // 显式封堵所有 UNC 网络路径（含双引号包裹形式 `\\...` / `"\\..."`），绝对禁止触碰文件系统
    if leading.starts_with("\\\\") || leading.starts_with("\"\\\\") {
        return None;
    }

    let mut probes_used: usize = 0;

    // 形态 1：双引号包裹的本地固定盘路径 `"X:\..."` 后跟至少一个空白字符
    if let Some(after_open_quote) = leading.strip_prefix('"') {
        let close_rel = after_open_quote.find('"')?;
        let inner = &after_open_quote[..close_rel];
        let after_close = &after_open_quote[close_rel + 1..];
        if !after_close.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
        if inner.len() > MAX_AUTO_SCOPE_PATH_LEN || !is_drive_path_prefix(inner) {
            return None;
        }
        if !is_fast_drive(inner.as_bytes()[0]) {
            return None;
        }
        if has_invalid_scope_chars(inner) {
            return None;
        }
        let norm = normalize_folder_scope_path(inner)?;
        if norm.starts_with("\\\\") || norm.len() > MAX_AUTO_SCOPE_PATH_LEN {
            return None;
        }
        if is_dir_fn(&norm) {
            return Some((norm, after_close.trim_start().to_string()));
        }
        return None;
    }

    // 形态 2：未加引号的裸盘符路径 `X:\...` 或 `X:/...`
    if !is_drive_path_prefix(leading) {
        return None;
    }
    // Win32 `GetDriveTypeW` 固定盘守卫：仅放行 DRIVE_FIXED / DRIVE_RAMDISK，杜绝离线网盘/光驱/慢 U 盘同步阻塞
    if !is_fast_drive(leading.as_bytes()[0]) {
        return None;
    }

    // 非“末尾带空格”分支：仅当字符串形如完整本地固定盘路径且长度 <= 260 时才做 1 次存在性检查，
    // 防止粘贴完整带空格目录/文件路径时被腰斩，同时避免异常超长输入触发无意义探测。
    let has_trailing_ws = leading.chars().last().is_some_and(char::is_whitespace);
    if !has_trailing_ws
        && leading.len() <= MAX_AUTO_SCOPE_PATH_LEN
        && !has_invalid_scope_chars(leading)
    {
        if let Some(full_norm) = normalize_folder_scope_path(leading) {
            if !full_norm.starts_with("\\\\")
                && full_norm.len() <= MAX_AUTO_SCOPE_PATH_LEN
                && probes_used < MAX_LOCAL_DIR_PROBES
            {
                probes_used += 1;
                if exists_fn(&full_norm) {
                    return None;
                }
            }
        }
    }

    const MAX_SPACE_BOUNDARIES: usize = 8;
    let mut boundaries: Vec<usize> = Vec::with_capacity(MAX_SPACE_BOUNDARIES);
    let mut prev_was_ws = false;
    for (byte_idx, ch) in leading.char_indices() {
        if byte_idx > MAX_AUTO_SCOPE_PATH_LEN {
            break;
        }
        let is_ws = ch.is_whitespace();
        if is_ws && !prev_was_ws && byte_idx >= 3 {
            boundaries.push(byte_idx);
            if boundaries.len() >= MAX_SPACE_BOUNDARIES {
                break;
            }
        }
        prev_was_ws = is_ws;
    }

    if boundaries.is_empty() {
        return None;
    }

    for &end_idx in boundaries.iter().rev() {
        if probes_used >= MAX_LOCAL_DIR_PROBES {
            break;
        }
        let cand_raw = &leading[..end_idx];
        if cand_raw.len() > MAX_AUTO_SCOPE_PATH_LEN || has_invalid_scope_chars(cand_raw) {
            continue;
        }
        let Some(norm) = normalize_folder_scope_path(cand_raw) else {
            continue;
        };
        if norm.starts_with("\\\\") || norm.len() > MAX_AUTO_SCOPE_PATH_LEN {
            continue;
        }
        probes_used += 1;
        if is_dir_fn(&norm) {
            // 同前缀目录防腰斩保护：若该空格之后延续到下一个路径分隔符构成更长的真实磁盘路径
            //（例如同时存在 `C:\Temp\App` 与 `C:\Temp\App 2026\a.psd`），则此处空格属于目录名内部，绝不截断
            let tail = &leading[end_idx..];
            if let Some(rel_sep) = tail.find(['\\', '/']) {
                let extended_raw = &leading[..end_idx + rel_sep];
                if extended_raw.len() <= MAX_AUTO_SCOPE_PATH_LEN
                    && !has_invalid_scope_chars(extended_raw)
                {
                    if let Some(ext_norm) = normalize_folder_scope_path(extended_raw) {
                        if !ext_norm.starts_with("\\\\")
                            && ext_norm.len() <= MAX_AUTO_SCOPE_PATH_LEN
                        {
                            if probes_used >= MAX_LOCAL_DIR_PROBES {
                                // 探测预算已耗尽，无法核实非同前缀路径，保守放弃提取以防误腰斩
                                return None;
                            }
                            probes_used += 1;
                            if exists_fn(&ext_norm) {
                                continue;
                            }
                        }
                    }
                }
            }
            let rest = tail.trim_start().to_string();
            return Some((norm, rest));
        }
    }

    None
}

/// 纯函数：识别搜索框开头裸粘贴或输入的真实本地固定盘文件夹路径（含空格 / 引号包裹），
/// 一旦路径后跟空白字符即自动提取为 `(规范化目录路径, 剩余查询词)`，供 UI 瞬时转为目录作用域胶囊。
/// 严格受 Win32 `GetDriveTypeW` 固定盘/内存盘白名单与单次最多 6 次探测硬上限保护，绝不在主线程阻塞。
pub fn extract_leading_existing_dir_scope(input: &str) -> Option<(String, String)> {
    extract_leading_existing_dir_scope_with_probes(
        input,
        is_local_fast_fixed_drive_letter,
        |p| std::path::Path::new(p).is_dir(),
        |p| std::path::Path::new(p).exists(),
    )
}

/// 生成目录作用域胶囊的简洁显示标签（根目录显示 `X:\`，其余显示末级目录名）
pub(super) fn folder_scope_display_label(scope: &str) -> String {
    if scope.len() == 3 && scope.ends_with(":\\") {
        return scope.to_string();
    }
    scope
        .rsplit('\\')
        .find(|s| !s.is_empty())
        .unwrap_or(scope)
        .to_string()
}

/// 将目录作用域注入查询语句（按引号外顶层 `|` 逐支注入，防止 OR 右支逃逸目录作用域）
pub(super) fn apply_folder_scope_to_query(base_query: &str, scope_path: &str) -> String {
    let scope_prefix = if scope_path.ends_with('\\') {
        scope_path.to_string()
    } else {
        format!("{scope_path}\\")
    };
    let scope_token = format!("\"{scope_prefix}\"");
    let trimmed = base_query.trim();
    if trimmed.is_empty() {
        return scope_token;
    }
    // 按引号外顶层 `|` 拆分支，防止 OR 右支逃逸目录作用域
    let mut branches = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '|' && !in_quotes {
            let part = trimmed[start..idx].trim();
            if !part.is_empty() {
                branches.push(part);
            }
            start = idx + 1;
        }
    }
    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        branches.push(tail);
    }
    if branches.len() <= 1 {
        format!("{scope_token} {trimmed}")
    } else {
        branches
            .into_iter()
            .map(|b| format!("{scope_token} {b}"))
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_type_allowlist_only_permits_fixed_and_ramdisk() {
        // DRIVE_UNKNOWN=0, DRIVE_NO_ROOT_DIR=1, DRIVE_REMOVABLE=2,
        // DRIVE_FIXED=3, DRIVE_REMOTE=4, DRIVE_CDROM=5, DRIVE_RAMDISK=6
        assert!(!is_drive_type_fast_local(0));
        assert!(!is_drive_type_fast_local(1));
        assert!(!is_drive_type_fast_local(2));
        assert!(is_drive_type_fast_local(3));
        assert!(!is_drive_type_fast_local(4));
        assert!(!is_drive_type_fast_local(5));
        assert!(is_drive_type_fast_local(6));
        assert!(!is_drive_type_fast_local(99));
    }

    #[test]
    fn unc_paths_short_circuit_with_zero_filesystem_probes() {
        let unc_inputs = [
            "\\\\192.0.2.1\\Shared Docs\\Design 2026\\ psd",
            "  \\\\fileserver\\Dept Share\\2026 report",
            "\"\\\\192.0.2.1\\Shared Docs\\Design 2026\" psd",
            "\"\\\\fileserver\\share\" ",
        ];
        for raw in unc_inputs {
            let mut drive_checks = 0usize;
            let mut dir_probes = 0usize;
            let mut exists_probes = 0usize;
            let res = extract_leading_existing_dir_scope_with_probes(
                raw,
                |_| {
                    drive_checks += 1;
                    true
                },
                |_| {
                    dir_probes += 1;
                    true
                },
                |_| {
                    exists_probes += 1;
                    true
                },
            );
            assert_eq!(res, None, "UNC 路径绝不得提取为本地磁盘探测作用域: {raw}");
            assert_eq!(drive_checks, 0, "UNC 路径应先于盘符检查直接短路: {raw}");
            assert_eq!(dir_probes, 0, "UNC 路径禁止调用 is_dir: {raw}");
            assert_eq!(exists_probes, 0, "UNC 路径禁止调用 exists: {raw}");

            // 端到端真实入口亦必须毫秒级安全短路
            let t0 = std::time::Instant::now();
            assert_eq!(extract_leading_existing_dir_scope(raw), None);
            assert!(t0.elapsed().as_millis() < 200);
        }
    }

    #[test]
    fn non_fixed_or_missing_drives_short_circuit_with_zero_probes() {
        let remote_or_missing_inputs = [
            "Z:\\Mapped Share\\Projects 2026 psd",
            "\"Z:\\Mapped Share\\Projects 2026\" psd",
            "E:\\Removable Backup\\Photos 2026 ",
            "Y:/Offline NAS/Docs report",
        ];
        for raw in remote_or_missing_inputs {
            let mut dir_probes = 0usize;
            let mut exists_probes = 0usize;
            let res = extract_leading_existing_dir_scope_with_probes(
                raw,
                |_| false,
                |_| {
                    dir_probes += 1;
                    true
                },
                |_| {
                    exists_probes += 1;
                    true
                },
            );
            assert_eq!(res, None, "非固定盘必须安全短路: {raw}");
            assert_eq!(dir_probes, 0, "非固定盘严禁调用 is_dir: {raw}");
            assert_eq!(exists_probes, 0, "非固定盘严禁调用 exists: {raw}");
        }

        // 在本机动态寻找一个不存在/非固定盘符，验证真实 Win32 GetDriveTypeW 守卫直接短路
        if let Some(unused_letter) = (b'A'..=b'Z').rev().find(|&c| !is_local_fast_fixed_drive_letter(c)) {
            let ch = unused_letter as char;
            let probe_input = format!("{ch}:\\Offline Drive\\Sub Folder psd");
            let t0 = std::time::Instant::now();
            assert_eq!(extract_leading_existing_dir_scope(&probe_input), None);
            assert!(t0.elapsed().as_millis() < 200);
        }
    }

    #[test]
    fn long_spaced_input_respects_probe_budget_and_path_len_guard() {
        // 1. 超过 260 字符的无尾随空格超长串：跳过完整路径 exists()，且边界探测严格 <= MAX_LOCAL_DIR_PROBES
        let mut oversized = String::from("C:\\NoSuchRootDir");
        for idx in 0..120 {
            oversized.push_str(&format!(" token{idx:03}"));
        }
        assert!(oversized.len() > MAX_AUTO_SCOPE_PATH_LEN);

        let mut dir_probes = 0usize;
        let mut exists_probes = 0usize;
        let res = extract_leading_existing_dir_scope_with_probes(
            &oversized,
            |_| true,
            |_| {
                dir_probes += 1;
                false
            },
            |_| {
                exists_probes += 1;
                false
            },
        );
        assert_eq!(res, None);
        assert_eq!(
            exists_probes, 0,
            "超长非尾随空格字符串不得触发完整路径 exists() 检查"
        );
        assert!(
            dir_probes + exists_probes <= MAX_LOCAL_DIR_PROBES,
            "单次调用总探测数不得超过 {MAX_LOCAL_DIR_PROBES}，实际={}",
            dir_probes + exists_probes
        );

        // 2. 合理长度（<= 260）但包含多于 8 个空格的无尾随空格串：总探测（exists + is_dir）严格 <= 6
        let many_spaces = "C:\\a b c d e f g h i j k l m n";
        assert!(many_spaces.len() <= MAX_AUTO_SCOPE_PATH_LEN);
        let mut dir_probes_2 = 0usize;
        let mut exists_probes_2 = 0usize;
        let res2 = extract_leading_existing_dir_scope_with_probes(
            many_spaces,
            |_| true,
            |_| {
                dir_probes_2 += 1;
                false
            },
            |_| {
                exists_probes_2 += 1;
                false
            },
        );
        assert_eq!(res2, None);
        let total_probes = dir_probes_2 + exists_probes_2;
        assert!(
            total_probes <= MAX_LOCAL_DIR_PROBES,
            "合理长度多空格串总探测数不得超过 {MAX_LOCAL_DIR_PROBES}，实际={total_probes}"
        );

        // 3. 端到端真实入口毫秒级返回不阻塞
        let t0 = std::time::Instant::now();
        assert_eq!(extract_leading_existing_dir_scope(&oversized), None);
        assert!(t0.elapsed().as_millis() < 200);
    }
}
