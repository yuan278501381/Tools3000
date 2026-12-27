use super::*;
use crate::core::win_utils::{get_window_class_name, to_wide};
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, IServiceProvider, CLSCTX_ALL, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellLinkW, IShellWindows, IWebBrowserApp,
    SHGetPathFromIDListW, ShellLink, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, IsWindow, IsWindowVisible};

const SID_STOP_LEVEL_BROWSER: GUID = GUID::from_u128(0x4c96be40_915c_11cf_99d3_00aa004ae837);
pub fn is_explorer_folder_window(hwnd: HWND, process_name: &str) -> bool {
    if !process_name.eq_ignore_ascii_case("explorer.exe") {
        return false;
    }
    let cls = get_window_class_name(hwnd);
    cls == "CabinetWClass" || cls == "ExploreWClass"
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. Windows 资源管理器 (IShellWindows + Win11 ShellTabWindowClass) 精准目录枚举
// ─────────────────────────────────────────────────────────────────────────────

fn find_active_shell_tab_hwnd(explorer_top: HWND) -> Option<HWND> {
    if explorer_top.0.is_null() || !unsafe { IsWindow(Some(explorer_top)).as_bool() } {
        return None;
    }
    let cls = to_wide("ShellTabWindowClass");
    let mut first_fallback: Option<HWND> = None;
    let mut cursor = HWND::default();
    loop {
        let next = unsafe {
            FindWindowExW(Some(explorer_top), Some(cursor), PCWSTR(cls.as_ptr()), PCWSTR::null())
        };
        let Ok(tab) = next else {
            break;
        };
        if tab.0.is_null() {
            break;
        }
        if first_fallback.is_none() {
            first_fallback = Some(tab);
        }
        if unsafe { IsWindowVisible(tab).as_bool() } {
            return Some(tab);
        }
        cursor = tab;
    }
    first_fallback
}

fn query_shell_browser_folder_path(browser: &IShellBrowser) -> Option<String> {
    unsafe {
        let view = browser.QueryActiveShellView().ok()?;
        let folder_view: IFolderView = view.cast().ok()?;
        let persist: IPersistFolder2 = folder_view.GetFolder().ok()?;
        let pidl = persist.GetCurFolder().ok()?;
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
        if !ok {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let raw = String::from_utf16_lossy(&buf[..len]);
        let norm = normalize_windows_path(&raw);
        if is_plausible_windows_abs_path(&norm) {
            Some(norm)
        } else {
            None
        }
    }
}

/// 枚举当前所有 Windows 资源管理器窗口的激活标签页物理目录：HWND(isize) -> "C:\repo\Tools3000"
pub fn query_all_open_explorer_folders() -> HashMap<isize, String> {
    let mut result: HashMap<isize, String> = HashMap::new();
    unsafe {
        let Ok(shell_windows): windows::core::Result<IShellWindows> =
            CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)
        else {
            return result;
        };
        let Ok(count) = shell_windows.Count() else {
            return result;
        };

        for idx in 0..count {
            let v_index = VARIANT::from(idx);
            let Ok(disp) = shell_windows.Item(&v_index) else {
                continue;
            };
            let Ok(app): windows::core::Result<IWebBrowserApp> = disp.cast() else {
                continue;
            };
            let Ok(top_raw) = app.HWND() else {
                continue;
            };
            if top_raw.0 == 0 {
                continue;
            }
            let top_hwnd = HWND(top_raw.0 as *mut std::ffi::c_void);
            if !IsWindow(Some(top_hwnd)).as_bool() {
                continue;
            }

            // Win11 多标签精准锁定当前可见激活标签页，避免后台隐藏标签页顶替
            let active_tab = find_active_shell_tab_hwnd(top_hwnd);
            let mut browser_opt: Option<IShellBrowser> = None;
            if let Ok(sp) = app.cast::<IServiceProvider>()
                && let Ok(sb) = sp.QueryService::<IShellBrowser>(&SID_STOP_LEVEL_BROWSER) {
                    browser_opt = Some(sb);
                }
            let is_exact_active_tab = if let Some(active_tab_hwnd) = active_tab {
                browser_opt
                    .as_ref()
                    .and_then(|sb| sb.GetWindow().ok())
                    .map(|bh| bh == active_tab_hwnd)
                    .unwrap_or(false)
            } else {
                true
            };
            if !is_exact_active_tab {
                continue;
            }

            let mut folder_path: Option<String> = None;
            if let Ok(bstr_url) = app.LocationURL() {
                let url_str = bstr_url.display().to_string();
                if !url_str.is_empty() {
                    folder_path = decode_file_uri_to_windows_path(&url_str);
                }
            }
            if folder_path.is_none()
                && let Some(ref sb) = browser_opt {
                    folder_path = query_shell_browser_folder_path(sb);
                }

            if let Some(p) = folder_path {
                result.insert(top_hwnd.0 as isize, p);
            }
        }
    }
    result
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. VS Code 家族与 JetBrains 全家桶具体项目路径反推引擎
// ─────────────────────────────────────────────────────────────────────────────

const MAX_RECENT_LNK_SCAN: usize = 120;
const RECENT_SCAN_BUDGET: Duration = Duration::from_millis(120);
const WIN32_DRIVE_REMOVABLE: u32 = 2;
const WIN32_DRIVE_FIXED: u32 = 3;
const WIN32_DRIVE_RAMDISK: u32 = 6;

/// 判定目标路径所在盘符是否为本地快速可访问卷（显式排除 UNC 网络共享、远程映射盘、光驱与离线无效盘，防阻塞数秒）
fn is_fast_local_volume_path(path: &str, drive_cache: &mut HashMap<u8, bool>) -> bool {
    let b = path.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        // UNC (\\server\share) 等网络路径跳过自动扫盘，防止断网 SMB 阻塞
        return false;
    }
    let drv = b[0].to_ascii_uppercase();
    *drive_cache.entry(drv).or_insert_with(|| {
        let root = [drv as u16, b':' as u16, b'\\' as u16, 0];
        let dtype = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        matches!(
            dtype,
            WIN32_DRIVE_FIXED | WIN32_DRIVE_RAMDISK | WIN32_DRIVE_REMOVABLE
        )
    })
}

/// 复用单实例 IShellLinkW/IPersistFile 解析单个 .lnk 快捷方式目标路径与缓存目录标记（0 额外磁盘 stat）
fn resolve_lnk_target_with_reused_com(
    link: &IShellLinkW,
    persist: &IPersistFile,
    lnk_path: &Path,
) -> Option<(String, bool)> {
    let wide = to_wide(lnk_path.to_str()?);
    unsafe {
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let mut find_data = WIN32_FIND_DATAW::default();
        link.GetPath(&mut buf, &mut find_data, 0).ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len < 3 {
            return None;
        }
        let raw = String::from_utf16_lossy(&buf[..len]);
        let norm = normalize_windows_path(&raw);
        if !is_plausible_windows_abs_path(&norm) {
            return None;
        }
        let is_dir = (find_data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
        Some((norm, is_dir))
    }
}

/// 扫描 `%APPDATA%\Microsoft\Windows\Recent\*.lnk` 最近有效本地文档/目录（单 COM 实例复用 + 零全量 stat + 120ms 硬预算）
pub fn collect_windows_recent_documents() -> Vec<RecentDocumentEntry> {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return Vec::new();
    };
    let recent_dir = PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Recent");
    let Ok(entries) = std::fs::read_dir(&recent_dir) else {
        return Vec::new();
    };
    let mut lnks: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.extension()?.to_str()?.eq_ignore_ascii_case("lnk") {
                return None;
            }
            let mtime = e.metadata().ok()?.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((mtime, p))
        })
        .collect();
    lnks.sort_by_key(|a| std::cmp::Reverse(a.0));

    let Ok(link): windows::core::Result<IShellLinkW> =
        (unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) })
    else {
        return Vec::new();
    };
    let Ok(persist): windows::core::Result<IPersistFile> = link.cast() else {
        return Vec::new();
    };

    let started = Instant::now();
    let mut drive_cache: HashMap<u8, bool> = HashMap::new();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (_, lnk) in lnks.into_iter().take(MAX_RECENT_LNK_SCAN) {
        if started.elapsed() >= RECENT_SCAN_BUDGET {
            break;
        }
        let Some((target, is_dir)) = resolve_lnk_target_with_reused_com(&link, &persist, &lnk)
        else {
            continue;
        };
        if !is_fast_local_volume_path(&target, &mut drive_cache) {
            continue;
        }
        let key = normalize_path_key(&target);
        if !seen.insert(key) {
            continue;
        }
        // 不在此处对 120 个历史目标逐个 std::fs::metadata() 触发漫长磁盘/杀软扫描；
        // 直接复用 .lnk 头内置 dwFileAttributes 标记目录，仅在窗口标题实际命中后才按需验证磁盘存在性！
        if let Some(entry) = RecentDocumentEntry::from_path(target, is_dir) {
            out.push(entry);
        }
    }
    out
}

/// 捕获窗口时的统一全谱系目标识别入口（支持文件夹 + IDE 项目 + Win11 记事本 + Typora/Word/Excel/PDF/Sublime 等任意具体文档）：
pub fn resolve_captured_window_target_with_context(
    hwnd: HWND,
    process_name: &str,
    title: &str,
    raw_args: &str,
    ctx: &WorkspaceCaptureContext,
) -> ResolvedWorkspaceTarget {
    // 1. Windows 资源管理器真实文件夹识别
    if is_explorer_folder_window(hwnd, process_name)
        && let Some(folder) = ctx.explorer_folders.get(&(hwnd.0 as isize)) {
            let norm = normalize_windows_path(folder);
            if !norm.is_empty() {
                let leaf = extract_project_leaf_name(&norm);
                return ResolvedWorkspaceTarget {
                    entry_kind: "folder",
                    launch_args: quote_windows_path_arg(&norm),
                    display_name: leaf,
                    project_path: norm,
                };
            }
        }

    let base_name = derive_base_friendly_app_name(process_name, title);

    // 2. VS Code 家族（VS Code / Insiders / Cursor / Windsurf / Antigravity / VSCodium / Trae）
    if let Some(spec) = lookup_vscode_spec(process_name) {
        let from_cli = extract_target_path_from_cli(raw_args, true);
        let project_path = if let Some(p) = from_cli {
            Some(p)
        } else {
            let mut candidates = ctx
                .vscode_storage_cache
                .get(spec.appdata_dir)
                .cloned()
                .unwrap_or_else(|| read_vscode_storage_candidates_from_appdata(spec.appdata_dir));
            // 补充 Recent 中的目录候选（兜底全新打开且尚未刷新 storage.json 的 IDE 窗口）
            for rec in &ctx.recent_docs {
                if rec.is_dir {
                    candidates.push((rec.path.clone(), 1));
                }
            }
            match_vscode_project_from_candidates(title, &candidates, true)
        };

        if let Some(proj) = project_path {
            let leaf = extract_project_leaf_name(&proj);
            let display = if leaf.is_empty() {
                base_name
            } else {
                format!("{base_name} · {leaf}")
            };
            return ResolvedWorkspaceTarget {
                entry_kind: "app",
                launch_args: quote_windows_path_arg(&proj),
                display_name: display,
                project_path: proj,
            };
        }

        return ResolvedWorkspaceTarget {
            entry_kind: "app",
            project_path: String::new(),
            display_name: base_name,
            launch_args: sanitize_cli_args_for_storage(process_name, raw_args),
        };
    }

    // 3. JetBrains 全家桶
    if let Some(spec) = lookup_jetbrains_spec(process_name) {
        let from_cli = extract_target_path_from_cli(raw_args, true);
        let project_path = if let Some(p) = from_cli {
            Some(p)
        } else {
            let candidates = ctx
                .jetbrains_cache
                .get(spec.product_prefix)
                .cloned()
                .unwrap_or_else(|| read_jetbrains_candidates_from_appdata(spec.product_prefix));
            match_jetbrains_project_from_candidates(title, &candidates, true)
        };

        if let Some(proj) = project_path {
            let leaf = extract_project_leaf_name(&proj);
            let display = if leaf.is_empty() {
                base_name
            } else {
                format!("{base_name} · {leaf}")
            };
            return ResolvedWorkspaceTarget {
                entry_kind: "app",
                launch_args: quote_windows_path_arg(&proj),
                display_name: display,
                project_path: proj,
            };
        }
    }

    // 4. Windows 11 Store 记事本 / 经典记事本深度解析（/SESSION Base64 + TabState/*.bin + CLI + Recent）
    if process_name.eq_ignore_ascii_case("notepad.exe") {
        let mut notepad_direct: Vec<String> = Vec::new();
        if let Some(p) = decode_notepad_session_arg(raw_args) {
            notepad_direct.push(p);
        }
        if let Some(p) = extract_target_path_from_cli(raw_args, true) {
            notepad_direct.push(p);
        }
        notepad_direct.extend(ctx.notepad_tab_paths.iter().cloned());

        let matched = match_document_from_candidates(
            process_name,
            title,
            &notepad_direct,
            &ctx.recent_docs,
            true,
        )
        .or_else(|| {
            // 若仅有一条有效 /SESSION 解码路径且磁盘存在，直接兜底命中
            notepad_direct
                .into_iter()
                .find(|p| Path::new(p).is_file())
        });

        if let Some(doc_path) = matched {
            let leaf = extract_project_leaf_name(&doc_path);
            let display = if leaf.is_empty() {
                base_name
            } else {
                format!("{base_name} · {leaf}")
            };
            return ResolvedWorkspaceTarget {
                entry_kind: "app",
                launch_args: quote_windows_path_arg(&doc_path),
                display_name: display,
                project_path: doc_path,
            };
        }

        return ResolvedWorkspaceTarget {
            entry_kind: "app",
            project_path: String::new(),
            display_name: base_name,
            launch_args: String::new(),
        };
    }

    // 5. 全谱系文档/文本/终端/专业软件（Typora, Word, Excel, PowerPoint, WPS, PDF, Sublime, Notepad++, Windows Terminal 等）
    let clean_args = sanitize_cli_args_for_storage(process_name, raw_args);
    let mut resolved_target = extract_target_path_from_cli(raw_args, true)
        .or_else(|| extract_abs_path_from_title(title, true));

    if resolved_target.is_none() && !is_browser_process(process_name) {
        let direct_pool: &[String] = if process_name.eq_ignore_ascii_case("sublime_text.exe") {
            &ctx.sublime_paths
        } else {
            &[]
        };
        resolved_target = match_document_from_candidates(
            process_name,
            title,
            direct_pool,
            &ctx.recent_docs,
            true,
        );
    }

    if let Some(target_path) = resolved_target {
        let leaf = extract_project_leaf_name(&target_path);
        let display = if !leaf.is_empty() {
            format!("{base_name} · {leaf}")
        } else {
            base_name
        };
        let is_wt = process_name.eq_ignore_ascii_case("windowsterminal.exe");
        let launch_args = if is_wt {
            format!("-d {}", quote_windows_path_arg(&target_path))
        } else if !clean_args.is_empty()
            && clean_args
                .to_ascii_lowercase()
                .contains(&target_path.to_ascii_lowercase())
        {
            clean_args
        } else {
            quote_windows_path_arg(&target_path)
        };
        return ResolvedWorkspaceTarget {
            entry_kind: "app",
            project_path: target_path,
            display_name: display,
            launch_args,
        };
    }

    ResolvedWorkspaceTarget {
        entry_kind: "app",
        project_path: String::new(),
        display_name: base_name,
        launch_args: clean_args,
    }
}
