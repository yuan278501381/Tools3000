// ─────────────────────────────────────────────────────────────────────────────
// core/project_resolver.rs — 工作区精准路径识别引擎（资源管理器目录 + IDE 具体项目）
//
// 核心能力（MECE 分层，零重型第三方依赖，原生兼容 x64 & ARM64）:
//   1. Windows 资源管理器 (CabinetWClass / ExploreWClass):
//      经 COM IShellWindows + Win11 ShellTabWindowClass 可见激活页精准读取真实绝对路径
//      （含中文目录与 UNC 共享目录），彻底解决 explorer.exe 单进程无 CLI 参数的历史痛点。
//   2. VS Code / Electron IDE 家族 (VS Code, Insiders, Cursor, Windsurf, Antigravity, VSCodium, Trae):
//      解析 %APPDATA%\<Product>\User\globalStorage\storage.json 的 4 级权威路径池
//      （openedWindows > lastActiveWindow > backupWorkspaces > profileAssociations.workspaces），
//      结合窗口标题项目段一对一精确反推真实项目根目录或 .code-workspace，多开项目绝不串窗。
//   3. JetBrains 全家桶 (IntelliJ IDEA, PyCharm, CLion, GoLand, WebStorm, Rider, RustRover, Android Studio 等):
//      解析 recentProjects.xml（自动展开 $USER_HOME$）并与窗口标题首段精准对齐。
//   4. 通用命令行路径提取与噪声剥离：过滤 Electron/Chromium 内部 flag，识别 Windows Terminal -d 等参数。
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::WorkspaceAppEntry;
use crate::core::json::{parse_json, JsonValue};
use crate::core::win_utils::{get_window_class_name, resolve_windows_explorer_exe, to_wide};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use windows::core::{Interface, GUID, PCWSTR, VARIANT};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, IServiceProvider, CLSCTX_ALL, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellLinkW, IShellWindows, IWebBrowserApp,
    SHGetPathFromIDListW, ShellLink, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, IsWindow, IsWindowVisible};

/// SID_STopLevelBrowser = {4C96BE40-915C-11CF-99D3-00AA004AE837}
const SID_STOP_LEVEL_BROWSER: GUID = GUID::from_u128(0x4c96be40_915c_11cf_99d3_00aa004ae837);

/// 捕获/归一化后的精准目标元数据
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWorkspaceTarget {
    /// "folder" | "app"
    pub entry_kind: &'static str,
    /// 真实文件夹路径或 IDE 具体项目目录 / .code-workspace 路径（普通应用为空）
    pub project_path: String,
    /// 面向用户的友好显示名（文件夹名 / "Visual Studio Code · Tools3000" / 应用名）
    pub display_name: String,
    /// 清洗后的精准启动参数（可直接传给启动引擎）
    pub launch_args: String,
    /// 用于复用匹配已有窗口的项目特征词（小写）
    #[allow(dead_code)]
    pub match_token: String,
}

#[derive(Debug, Clone, Copy)]
struct VsCodeFamilySpec {
    exe_stem: &'static str,
    appdata_dir: &'static str,
    display_name: &'static str,
}

const VSCODE_FAMILY: &[VsCodeFamilySpec] = &[
    VsCodeFamilySpec {
        exe_stem: "code",
        appdata_dir: "Code",
        display_name: "Visual Studio Code",
    },
    VsCodeFamilySpec {
        exe_stem: "code - insiders",
        appdata_dir: "Code - Insiders",
        display_name: "VS Code Insiders",
    },
    VsCodeFamilySpec {
        exe_stem: "cursor",
        appdata_dir: "Cursor",
        display_name: "Cursor",
    },
    VsCodeFamilySpec {
        exe_stem: "windsurf",
        appdata_dir: "Windsurf",
        display_name: "Windsurf",
    },
    VsCodeFamilySpec {
        exe_stem: "antigravity",
        appdata_dir: "Antigravity",
        display_name: "Antigravity",
    },
    VsCodeFamilySpec {
        exe_stem: "vscodium",
        appdata_dir: "VSCodium",
        display_name: "VSCodium",
    },
    VsCodeFamilySpec {
        exe_stem: "trae",
        appdata_dir: "Trae",
        display_name: "Trae",
    },
];

#[derive(Debug, Clone, Copy)]
struct JetBrainsSpec {
    exe_stem: &'static str,
    product_prefix: &'static str,
    display_name: &'static str,
}

const JETBRAINS_FAMILY: &[JetBrainsSpec] = &[
    JetBrainsSpec {
        exe_stem: "idea64",
        product_prefix: "IntelliJIdea",
        display_name: "IntelliJ IDEA",
    },
    JetBrainsSpec {
        exe_stem: "pycharm64",
        product_prefix: "PyCharm",
        display_name: "PyCharm",
    },
    JetBrainsSpec {
        exe_stem: "clion64",
        product_prefix: "CLion",
        display_name: "CLion",
    },
    JetBrainsSpec {
        exe_stem: "goland64",
        product_prefix: "GoLand",
        display_name: "GoLand",
    },
    JetBrainsSpec {
        exe_stem: "webstorm64",
        product_prefix: "WebStorm",
        display_name: "WebStorm",
    },
    JetBrainsSpec {
        exe_stem: "rider64",
        product_prefix: "Rider",
        display_name: "Rider",
    },
    JetBrainsSpec {
        exe_stem: "rustrover64",
        product_prefix: "RustRover",
        display_name: "RustRover",
    },
    JetBrainsSpec {
        exe_stem: "phpstorm64",
        product_prefix: "PhpStorm",
        display_name: "PhpStorm",
    },
    JetBrainsSpec {
        exe_stem: "datagrip64",
        product_prefix: "DataGrip",
        display_name: "DataGrip",
    },
    JetBrainsSpec {
        exe_stem: "studio64",
        product_prefix: "AndroidStudio",
        display_name: "Android Studio",
    },
];

// ─────────────────────────────────────────────────────────────────────────────
// 1. 路径与 file:/// URI 规范化工具（支持 UTF-8 中文百分号解码与 UNC 路径）
// ─────────────────────────────────────────────────────────────────────────────

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + b - b'a'),
        b'A'..=b'F' => Some(10 + b - b'A'),
        _ => None,
    }
}

/// 将 percent-encoded UTF-8 文本解码为标准 UTF-8 字符串（非法转义原样保留，绝不 panic）
pub fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(&e.into_bytes()).into_owned())
}

/// 规范化 Windows 绝对路径：剥离包裹引号、统一反斜杠、盘符大写、去除非根目录尾斜杠
pub fn normalize_windows_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut s = trimmed.replace('/', "\\");
    // 盘符统一大写（c:\repo -> C:\repo）
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let up = (b[0] as char).to_ascii_uppercase();
        s.replace_range(0..1, &up.to_string());
    }
    // 去除非根目录尾部反斜杠（保留 C:\ 与 \\server\share）
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    if s.len() == 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
        s.push('\\');
    }
    s
}

/// 生成大小写无关的归一化比较键（用于去重与 Explorer 窗口精准复用比对）
pub fn normalize_path_key(raw: &str) -> String {
    let norm = normalize_windows_path(raw);
    if norm.is_empty() {
        return String::new();
    }
    norm.to_lowercase()
}

/// 将 `file:///c%3A/repo/Tools3000`、`file:///C:/%E4%B8%AD%E6%96%87` 或 `file://server/share` 解码为标准 Windows 路径
pub fn decode_file_uri_to_windows_path(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    if !trimmed.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
        return None;
    }
    let body_full = &trimmed[7..];
    let body = match body_full.find(['?', '#']) {
        Some(pos) => &body_full[..pos],
        None => body_full,
    };
    if body.is_empty() {
        return None;
    }

    let mut is_unc = false;
    let rest: &str;
    if body.starts_with('/') || body.starts_with('\\') {
        let slash_count = body
            .bytes()
            .take_while(|&c| c == b'/' || c == b'\\')
            .count();
        if slash_count >= 2 {
            // file:////server/share
            is_unc = true;
        }
        rest = &body[slash_count..];
    } else if body.get(..10).is_some_and(|s| s.eq_ignore_ascii_case("localhost/")) {
        rest = &body[10..];
    } else if body.get(..10).is_some_and(|s| s.eq_ignore_ascii_case("localhost\\")) {
        rest = &body[10..];
    } else {
        // file://server/share/folder (UNC) 或 file://c:/foo
        let decoded_probe = percent_decode_utf8(body);
        let pb = decoded_probe.as_bytes();
        if pb.len() >= 2 && pb[0].is_ascii_alphabetic() && (pb[1] == b':' || pb[1] == b'|') {
            rest = body;
        } else {
            is_unc = true;
            rest = body;
        }
    }

    let mut decoded = percent_decode_utf8(rest);
    if decoded.is_empty() {
        return None;
    }
    if !is_unc {
        let db = decoded.as_bytes();
        if db.len() >= 2 && db[0].is_ascii_alphabetic() && db[1] == b'|' {
            decoded.replace_range(1..2, ":");
        }
    }
    let mut win_path = decoded.replace('/', "\\");
    if is_unc {
        while win_path.starts_with('\\') {
            win_path.remove(0);
        }
        win_path = format!("\\\\{win_path}");
    }
    let normalized = normalize_windows_path(&win_path);
    if is_plausible_windows_abs_path(&normalized) {
        Some(normalized)
    } else {
        None
    }
}

pub fn is_plausible_windows_abs_path(p: &str) -> bool {
    let b = p.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        return true;
    }
    if b.len() >= 5 && b[0] == b'\\' && b[1] == b'\\' && b[2] != b'\\' {
        return p[2..].contains('\\');
    }
    false
}

/// 提取文件夹或项目路径的友好叶名称（根目录 `C:\` 保留 `C:\`，`.code-workspace` 剥离后缀）
pub fn extract_project_leaf_name(path: &str) -> String {
    let norm = normalize_windows_path(path);
    if norm.is_empty() {
        return String::new();
    }
    let p = Path::new(&norm);
    if norm.to_ascii_lowercase().ends_with(".code-workspace") {
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            let t = stem.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
        let t = name.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    norm
}

/// 构造安全的 Windows 命令行路径参数（根目录 `C:\` 严禁写成 `"C:\"` 避免触发 CRT 转义引号陷阱）
pub fn quote_windows_path_arg(path: &str) -> String {
    let norm = normalize_windows_path(path);
    if norm.is_empty() {
        return String::new();
    }
    if norm.ends_with('\\') {
        if norm.contains(' ') || norm.contains('\t') {
            format!("\"{}\\\"", norm)
        } else {
            norm
        }
    } else if norm.contains(' ')
        || norm.contains('\t')
        || norm.contains('&')
        || norm.contains('(')
        || norm.contains(')')
    {
        format!("\"{norm}\"")
    } else {
        format!("\"{norm}\"")
    }
}

/// 校验一个进程是否属于 Windows 资源管理器文件窗口（排除桌面 Progman/WorkerW 与任务栏）
pub fn is_explorer_folder_window(hwnd: HWND, process_name: &str) -> bool {
    if !process_name.eq_ignore_ascii_case("explorer.exe") {
        return false;
    }
    let cls = get_window_class_name(hwnd);
    cls == "CabinetWClass" || cls == "ExploreWClass"
}

/// 校验一个工作区条目是否为文件夹类型（兼容旧 JSON 自动推断）
pub fn is_folder_workspace_entry(entry: &WorkspaceAppEntry) -> bool {
    if entry.entry_kind.eq_ignore_ascii_case("folder") {
        return true;
    }
    if entry.entry_kind.eq_ignore_ascii_case("app") {
        return false;
    }
    let is_explorer = entry.process_name.eq_ignore_ascii_case("explorer.exe")
        || entry
            .exe_path
            .to_ascii_lowercase()
            .ends_with("\\explorer.exe")
        || entry.exe_path.eq_ignore_ascii_case("explorer.exe");
    is_explorer && (!entry.project_path.trim().is_empty() || extract_dir_arg(&entry.args).is_some())
}

/// 提取条目关联的有效目标路径（文件夹、具体文档文件或 IDE 项目目录）：
/// 1. 优先返回显式 `project_path`；
/// 2. 兼容存量旧工作区自动自愈：自动解码 Windows 11 记事本 `/SESSION:<base64>` 协议载荷与 CLI 中的真实文档/文件夹路径。
pub fn effective_entry_project_path(entry: &WorkspaceAppEntry) -> String {
    let direct = normalize_windows_path(&entry.project_path);
    if !direct.is_empty() {
        return direct;
    }
    if let Some(decoded) = decode_notepad_session_arg(&entry.args) {
        return decoded;
    }
    if entry.process_name.eq_ignore_ascii_case("explorer.exe")
        || entry.entry_kind.eq_ignore_ascii_case("folder")
    {
        if let Some(p) = extract_dir_arg(&entry.args) {
            return p;
        }
    }
    if let Some(p) = extract_target_path_from_cli(&entry.args, false) {
        return p;
    }
    String::new()
}

/// 若条目关联了文件夹或具体项目目录，返回适合「打开终端 / 对话框原地跳转」的物理目录路径
/// （`.code-workspace` 文件自动取其父目录）
pub fn effective_entry_directory_for_jump(entry: &WorkspaceAppEntry) -> Option<String> {
    let p = effective_entry_project_path(entry);
    if p.is_empty() {
        return None;
    }
    let path_obj = Path::new(&p);
    if p.to_ascii_lowercase().ends_with(".code-workspace") || path_obj.is_file() {
        path_obj
            .parent()
            .and_then(|parent| parent.to_str())
            .map(normalize_windows_path)
            .filter(|s| !s.is_empty())
    } else {
        Some(p)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. Windows 资源管理器 (IShellWindows + Win11 ShellTabWindowClass) 精准目录枚举
// ─────────────────────────────────────────────────────────────────────────────

fn find_active_shell_tab_hwnd(explorer_top: HWND) -> Option<HWND> {
    if explorer_top.0.is_null() || !unsafe { IsWindow(explorer_top).as_bool() } {
        return None;
    }
    let cls = to_wide("ShellTabWindowClass");
    let mut first_fallback: Option<HWND> = None;
    let mut cursor = HWND::default();
    loop {
        let next = unsafe {
            FindWindowExW(explorer_top, cursor, PCWSTR(cls.as_ptr()), PCWSTR::null())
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
            if !IsWindow(top_hwnd).as_bool() {
                continue;
            }

            // Win11 多标签精准锁定当前可见激活标签页，避免后台隐藏标签页顶替
            let active_tab = find_active_shell_tab_hwnd(top_hwnd);
            let mut browser_opt: Option<IShellBrowser> = None;
            if let Ok(sp) = app.cast::<IServiceProvider>() {
                if let Ok(sb) = sp.QueryService::<IShellBrowser>(&SID_STOP_LEVEL_BROWSER) {
                    browser_opt = Some(sb);
                }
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
                let url_str = bstr_url.to_string();
                if !url_str.is_empty() {
                    folder_path = decode_file_uri_to_windows_path(&url_str);
                }
            }
            if folder_path.is_none() {
                if let Some(ref sb) = browser_opt {
                    folder_path = query_shell_browser_folder_path(sb);
                }
            }

            if let Some(p) = folder_path {
                result.insert(top_hwnd.0 as isize, p);
            }
        }
    }
    result
}

/// 查询单个资源管理器窗口当前的真实目录路径
#[allow(dead_code)]
pub fn query_explorer_window_folder(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    query_all_open_explorer_folders().remove(&(hwnd.0 as isize))
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. VS Code 家族与 JetBrains 全家桶具体项目路径反推引擎
// ─────────────────────────────────────────────────────────────────────────────

fn lookup_vscode_spec(process_name: &str) -> Option<&'static VsCodeFamilySpec> {
    let stem = Path::new(process_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(process_name)
        .trim()
        .to_ascii_lowercase();
    VSCODE_FAMILY.iter().find(|s| s.exe_stem == stem)
}

fn lookup_jetbrains_spec(process_name: &str) -> Option<&'static JetBrainsSpec> {
    let stem = Path::new(process_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(process_name)
        .trim()
        .to_ascii_lowercase();
    JETBRAINS_FAMILY.iter().find(|s| s.exe_stem == stem)
}

pub fn is_vscode_family_process(process_name: &str) -> bool {
    lookup_vscode_spec(process_name).is_some()
}

/// 从 storage.json 收集带优先级权重的候选项目路径池：(path, priority 1..=4)
pub fn collect_vscode_storage_candidates(root: &JsonValue) -> Vec<(String, i32)> {
    let mut best_by_key: HashMap<String, (String, i32)> = HashMap::new();
    let mut push_uri = |raw: &str, prio: i32| {
        let resolved = if raw.trim().get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
            decode_file_uri_to_windows_path(raw)
        } else {
            let norm = normalize_windows_path(raw);
            if is_plausible_windows_abs_path(&norm) {
                Some(norm)
            } else {
                None
            }
        };
        let Some(path) = resolved else {
            return;
        };
        let key = normalize_path_key(&path);
        if key.is_empty() {
            return;
        }
        best_by_key
            .entry(key)
            .and_modify(|e| {
                if prio > e.1 {
                    e.1 = prio;
                }
            })
            .or_insert((path, prio));
    };

    let mut extract_win_entry = |obj: &JsonValue, prio: i32| {
        if let Some(f) = obj.get("folder").and_then(|v| v.as_str()) {
            push_uri(f, prio);
        }
        if let Some(f) = obj.get("folderUri").and_then(|v| v.as_str()) {
            push_uri(f, prio);
        }
        if let Some(ws) = obj.get("workspace") {
            if let Some(cp) = ws.get("configPath").and_then(|v| v.as_str()) {
                push_uri(cp, prio);
            }
            if let Some(cp) = ws.get("configURIPath").and_then(|v| v.as_str()) {
                push_uri(cp, prio);
            }
        }
    };

    // 池 4（最高优先级）：当前打开窗口列表 windowsState.openedWindows[]
    if let Some(ws_state) = root.get("windowsState") {
        if let Some(opened) = ws_state.get("openedWindows").and_then(|v| v.as_array()) {
            for win_obj in opened {
                extract_win_entry(win_obj, 4);
            }
        }
        // 池 3：最后活跃窗口 windowsState.lastActiveWindow
        if let Some(last_win) = ws_state.get("lastActiveWindow") {
            extract_win_entry(last_win, 3);
        }
    }

    // 池 2：热备份工作区 backupWorkspaces.folders / workspaces
    if let Some(bw) = root.get("backupWorkspaces") {
        if let Some(folders) = bw.get("folders").and_then(|v| v.as_array()) {
            for f in folders {
                if let Some(uri) = f.get("folderUri").and_then(|v| v.as_str()) {
                    push_uri(uri, 2);
                }
            }
        }
        if let Some(workspaces) = bw.get("workspaces").and_then(|v| v.as_array()) {
            for w in workspaces {
                if let Some(uri) = w.get("configURIPath").and_then(|v| v.as_str()) {
                    push_uri(uri, 2);
                }
            }
        }
    }

    // 池 1：全量历史工作区 profileAssociations.workspaces 的全部 key
    if let Some(pa) = root.get("profileAssociations") {
        if let Some(JsonValue::Object(entries)) = pa.get("workspaces") {
            for (k, _) in entries {
                push_uri(k, 1);
            }
        }
    }

    let mut out: Vec<(String, i32)> = best_by_key.into_values().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// 零-panic ASCII 大小写无关后缀剥离（严格校验 UTF-8 char boundary，彻底杜绝多字节中文标题切片 panic）
#[inline]
pub fn strip_suffix_ascii_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if suffix.is_empty() || s.len() <= suffix.len() {
        return None;
    }
    let cut = s.len() - suffix.len();
    if !s.is_char_boundary(cut) {
        return None;
    }
    if s.get(cut..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
    {
        s.get(..cut)
    } else {
        None
    }
}

/// 零-panic ASCII 大小写无关前缀剥离（严格校验 UTF-8 char boundary）
#[inline]
pub fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() || s.len() < prefix.len() {
        return None;
    }
    let cut = prefix.len();
    if !s.is_char_boundary(cut) {
        return None;
    }
    if s.get(..cut)
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    {
        s.get(cut..)
    } else {
        None
    }
}

fn clean_title_segment(raw: &str) -> String {
    let mut s = raw
        .trim()
        .trim_start_matches(['●', '•', '*', ' '])
        .trim()
        .to_string();
    for suffix in [
        " (Workspace)",
        " (工作区)",
        " (工作區)",
        " [Administrator]",
        " [管理员]",
        " (Administrator)",
        " (管理员)",
    ] {
        if let Some(stripped) = strip_suffix_ascii_ci(&s, suffix) {
            s = stripped.trim().to_string();
        }
    }
    // 剥离尾部远程/容器标签（如 "Tools3000 [WSL: Ubuntu]" -> "Tools3000"）
    if let Some(br_pos) = s.rfind(" [") {
        if s.ends_with(']') && br_pos > 0 && s.is_char_boundary(br_pos) {
            s.truncate(br_pos);
            s = s.trim().to_string();
        }
    }
    s
}

/// 从 VS Code 家族窗口标题拆出候选项目名（由最可靠的项目段到次优段排列）
pub fn extract_vscode_title_project_candidates(title: &str) -> Vec<String> {
    let mut normalized = title.trim().to_string();
    if normalized.is_empty() {
        return Vec::new();
    }
    // 统一常见标题分隔符（ASCII " - " / Em-dash " — " / En-dash " – "）
    normalized = normalized.replace(" — ", " - ").replace(" – ", " - ");
    let mut parts: Vec<String> = normalized
        .split(" - ")
        .map(clean_title_segment)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Vec::new();
    }

    // 剥离尾部产品名段（如 "Visual Studio Code", "Cursor", "Antigravity"）以及系统截断省略尾段（如 "A..."）
    while parts.len() >= 2 {
        let Some(last) = parts.last() else {
            break;
        };
        let last_lower = last.to_ascii_lowercase();
        let is_truncated_tail = last.ends_with("...") || last.ends_with('…');
        let is_product_tail = last_lower.contains("visual studio code")
            || last_lower == "code"
            || last_lower == "cursor"
            || last_lower == "windsurf"
            || last_lower == "antigravity"
            || last_lower == "vscodium"
            || last_lower == "trae"
            || last_lower.contains("insiders");
        if is_product_tail || is_truncated_tail {
            parts.pop();
        } else {
            break;
        }
    }

    // 从右向左收集候选段（在 "file.rs - Tools3000" 中，最右侧即项目名 "Tools3000"）
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for seg in parts.into_iter().rev() {
        let k = seg.to_ascii_lowercase();
        if seen.insert(k) {
            candidates.push(seg);
        }
    }
    candidates
}

/// 纯逻辑：结合窗口标题与候选路径池，精准选出最佳匹配的 VS Code 项目路径
pub fn match_vscode_project_from_candidates(
    title: &str,
    candidates: &[(String, i32)],
    verify_disk_exists: bool,
) -> Option<String> {
    if candidates.is_empty() {
        return None;
    }
    let title_segs = extract_vscode_title_project_candidates(title);
    let mut best: Option<(i32, String)> = None;

    for (path, prio) in candidates {
        let leaf = extract_project_leaf_name(path);
        if leaf.is_empty() {
            continue;
        }
        let leaf_lower = leaf.to_ascii_lowercase();
        let mut score = -1i32;

        for (seg_idx, seg) in title_segs.iter().enumerate() {
            let seg_lower = seg.to_ascii_lowercase();
            let seg_bonus = if seg_idx == 0 { 40 } else { 10 };
            if leaf_lower == seg_lower {
                score = score.max(1000 + (*prio * 120) + seg_bonus);
            } else if path.to_ascii_lowercase() == seg_lower {
                score = score.max(1100 + (*prio * 120) + seg_bonus);
            }
        }

        // 若标题只有产品名（无具体文件/项目段），仅在 openedWindows 里恰好只有 1 个窗口时兜底命中
        if score < 0 && title_segs.is_empty() {
            let opened_count = candidates.iter().filter(|(_, p)| *p >= 4).count();
            if *prio >= 4 && opened_count == 1 {
                score = 600;
            }
        }

        if score >= 0 {
            if verify_disk_exists && Path::new(path).exists() {
                score += 60;
            }
            if best.as_ref().map_or(true, |(bs, _)| score > *bs) {
                best = Some((score, path.clone()));
            }
        }
    }

    best.map(|(_, p)| p)
}

fn read_vscode_storage_candidates_from_appdata(appdata_dir_name: &str) -> Vec<(String, i32)> {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return Vec::new();
    };
    let user_dir = PathBuf::from(appdata).join(appdata_dir_name).join("User");
    let storage_path = user_dir.join("globalStorage").join("storage.json");
    let mut best_by_key: HashMap<String, (String, i32)> = HashMap::new();
    if let Ok(raw) = std::fs::read_to_string(&storage_path) {
        if let Ok(root) = parse_json(&raw) {
            for (path, prio) in collect_vscode_storage_candidates(&root) {
                let k = normalize_path_key(&path);
                if !k.is_empty() {
                    best_by_key
                        .entry(k)
                        .and_modify(|e| {
                            if prio > e.1 {
                                e.1 = prio;
                            }
                        })
                        .or_insert((path, prio));
                }
            }
        }
    }

    // 第 5 级路径池：扫描 workspaceStorage/*/workspace.json（即时落盘，不依赖 storage.json 延迟刷盘）
    let ws_storage_dir = user_dir.join("workspaceStorage");
    if let Ok(entries) = std::fs::read_dir(&ws_storage_dir) {
        let now = SystemTime::now();
        let recent_window = Duration::from_secs(7 * 24 * 3600);
        for ent in entries.flatten().take(300) {
            let ws_json = ent.path().join("workspace.json");
            let Ok(raw) = std::fs::read_to_string(&ws_json) else {
                continue;
            };
            let Ok(val) = parse_json(&raw) else {
                continue;
            };
            let prio = ent
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|mt| now.duration_since(mt).ok())
                .map(|age| if age <= recent_window { 2 } else { 1 })
                .unwrap_or(1);
            for field in ["folder", "workspace"] {
                if let Some(uri) = val.get(field).and_then(|v| v.as_str()) {
                    let resolved = if uri.trim().get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
                        decode_file_uri_to_windows_path(uri)
                    } else {
                        let norm = normalize_windows_path(uri);
                        if is_plausible_windows_abs_path(&norm) {
                            Some(norm)
                        } else {
                            None
                        }
                    };
                    if let Some(path) = resolved {
                        let k = normalize_path_key(&path);
                        if !k.is_empty() {
                            best_by_key
                                .entry(k)
                                .and_modify(|e| {
                                    if prio > e.1 {
                                        e.1 = prio;
                                    }
                                })
                                .or_insert((path, prio));
                        }
                    }
                }
            }
        }
    }

    let mut out: Vec<(String, i32)> = best_by_key.into_values().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// 解析 JetBrains recentProjects.xml 内容，提取并展开 `$USER_HOME$` 路径列表
pub fn parse_jetbrains_recent_projects_xml(xml: &str, user_home: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let needle = "key=\"";
    let mut rest = xml;
    while let Some(pos) = rest.find(needle) {
        let after = &rest[pos + needle.len()..];
        let Some(end) = after.find('"') else {
            break;
        };
        let raw_key = &after[..end];
        rest = &after[end + 1..];

        let expanded = if raw_key.starts_with("$USER_HOME$") && !user_home.is_empty() {
            format!("{}{}", user_home.trim_end_matches(['\\', '/']), &raw_key["$USER_HOME$".len()..])
        } else {
            raw_key.to_string()
        };
        let norm = normalize_windows_path(&expanded);
        if is_plausible_windows_abs_path(&norm) {
            let k = normalize_path_key(&norm);
            if seen.insert(k) {
                out.push(norm);
            }
        }
    }
    out
}

fn read_jetbrains_candidates_from_appdata(product_prefix: &str) -> Vec<String> {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return Vec::new();
    };
    let user_home = std::env::var("USERPROFILE").unwrap_or_default();
    let vendor_dir = if product_prefix.eq_ignore_ascii_case("AndroidStudio") {
        PathBuf::from(&appdata).join("Google")
    } else {
        PathBuf::from(&appdata).join("JetBrains")
    };
    let Ok(entries) = std::fs::read_dir(&vendor_dir) else {
        return Vec::new();
    };

    let mut matching_dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.to_ascii_lowercase().starts_with(&product_prefix.to_ascii_lowercase()))
                    .unwrap_or(false)
        })
        .collect();
    // 新版本目录名称字典序更大（如 IntelliJIdea2025.3 > IntelliJIdea2024.2），优先最新
    matching_dirs.sort();
    matching_dirs.reverse();

    let mut all = Vec::new();
    let mut seen = HashSet::new();
    for dir in matching_dirs.into_iter().take(4) {
        let xml_path = dir.join("options").join("recentProjects.xml");
        if let Ok(raw) = std::fs::read_to_string(&xml_path) {
            for p in parse_jetbrains_recent_projects_xml(&raw, &user_home) {
                let k = normalize_path_key(&p);
                if seen.insert(k) {
                    all.push(p);
                }
            }
        }
    }
    all
}

pub fn match_jetbrains_project_from_candidates(
    title: &str,
    candidates: &[String],
    verify_disk_exists: bool,
) -> Option<String> {
    if candidates.is_empty() {
        return None;
    }
    let normalized = title.trim().replace(" — ", " - ").replace(" – ", " - ");
    let first_seg = normalized
        .split(" - ")
        .next()
        .map(clean_title_segment)
        .unwrap_or_default();
    if first_seg.is_empty() {
        return None;
    }
    let first_lower = first_seg.to_ascii_lowercase();
    let mut best: Option<(i32, String)> = None;
    for path in candidates {
        let leaf = extract_project_leaf_name(path);
        if leaf.eq_ignore_ascii_case(&first_lower) {
            let mut score = 1000;
            if verify_disk_exists && Path::new(path).exists() {
                score += 60;
            }
            if best.as_ref().map_or(true, |(bs, _)| score > *bs) {
                best = Some((score, path.clone()));
            }
        }
    }
    best.map(|(_, p)| p)
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. 命令行参数解析与噪声过滤
// ─────────────────────────────────────────────────────────────────────────────

/// 拆分 Windows 命令行参数（支持双引号嵌套路径与中文）
pub fn split_windows_cli_tokens(raw_args: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in raw_args.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

// ─────────────────────────────────────────────────────────────────────────────
// 3.5 Windows 11 Store 记事本 (/SESSION + TabState)、Sublime Session 与
//     全软件通用 Windows Recent (*.lnk) 上下文反推引擎
// ─────────────────────────────────────────────────────────────────────────────

/// 零第三方依赖标准 Base64 解码器（容错空白与可选尾填充，专用于解析 Win11 记事本 /SESSION:）
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn read_leb128_u32(bytes: &[u8], offset: &mut usize) -> Option<u32> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let b = *bytes.get(*offset)?;
        *offset += 1;
        result |= ((b & 0x7F) as u32) << shift;
        if (b & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn decode_utf16le_slice(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let u16s: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let s = String::from_utf16_lossy(&u16s);
    let trimmed = s.trim_matches('\0').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 兜底扫描二进制载荷中的 UTF-16LE Windows 绝对路径（抵御微软后续小版本调整头部偏移）
fn scan_utf16le_windows_path(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 12 {
        return None;
    }
    for start in 0..=bytes.len().saturating_sub(10) {
        let b0 = bytes[start];
        let b1 = bytes[start + 1];
        let b2 = bytes[start + 2];
        let b3 = bytes[start + 3];
        let b4 = bytes[start + 4];
        let b5 = bytes[start + 5];
        let is_drive = b0.is_ascii_alphabetic()
            && b1 == 0
            && b2 == b':'
            && b3 == 0
            && b4 == b'\\'
            && b5 == 0;
        let is_unc = b0 == b'\\' && b1 == 0 && b2 == b'\\' && b3 == 0 && b4 != 0 && b4 != b'\\';
        if !is_drive && !is_unc {
            continue;
        }
        let mut u16s = Vec::new();
        let mut pos = start;
        while pos + 1 < bytes.len() && u16s.len() < 520 {
            let code = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            if code == 0 || code < 0x20 || matches!(code, 0x22 | 0x3C | 0x3E | 0x7C | 0x2A | 0x3F) {
                break;
            }
            u16s.push(code);
            pos += 2;
        }
        if u16s.len() >= 4 {
            let candidate = normalize_windows_path(&String::from_utf16_lossy(&u16s));
            if is_plausible_windows_abs_path(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// 解码 Windows 11 Store 记事本命令行 `/SESSION:<base64>` 中封装的真实文件绝对路径
pub fn decode_notepad_session_arg(raw_args: &str) -> Option<String> {
    for tok in split_windows_cli_tokens(raw_args) {
        let Some(b64) = strip_prefix_ascii_ci(&tok, "/session:")
            .or_else(|| strip_prefix_ascii_ci(&tok, "-session:"))
        else {
            continue;
        };
        let bytes = decode_base64(b64)?;
        // 规范布局：16 字节 GUID + 1 字节 file_backed(0x01) + LEB128 字符数 + UTF-16LE 绝对路径
        if bytes.len() >= 20 && bytes[16] == 1 {
            let mut off = 17usize;
            if let Some(char_len) = read_leb128_u32(&bytes, &mut off) {
                let byte_len = (char_len as usize).saturating_mul(2);
                if char_len >= 4 && off + byte_len <= bytes.len() {
                    if let Some(raw_p) = decode_utf16le_slice(&bytes[off..off + byte_len]) {
                        let norm = normalize_windows_path(&raw_p);
                        if is_plausible_windows_abs_path(&norm) {
                            return Some(norm);
                        }
                    }
                }
            }
        }
        if let Some(scanned) = scan_utf16le_windows_path(&bytes) {
            return Some(scanned);
        }
    }
    None
}

/// 解析 Windows 11 Store 记事本 `LocalState\TabState\*.bin` 实时标签页文件中的真实文档路径
pub fn parse_notepad_tabstate_bin(bytes: &[u8]) -> Option<String> {
    // 规范布局：Magic "NP\0" (4E 50 00) + 1 字节 file_backed(0x01) + LEB128 字符数 + UTF-16LE 绝对路径
    if bytes.len() >= 10 && bytes[0] == 0x4E && bytes[1] == 0x50 && bytes[2] == 0x00 && bytes[3] == 0x01 {
        let mut off = 4usize;
        if let Some(char_len) = read_leb128_u32(bytes, &mut off) {
            let byte_len = (char_len as usize).saturating_mul(2);
            if char_len >= 4 && off + byte_len <= bytes.len() {
                if let Some(raw_p) = decode_utf16le_slice(&bytes[off..off + byte_len]) {
                    let norm = normalize_windows_path(&raw_p);
                    if is_plausible_windows_abs_path(&norm) {
                        return Some(norm);
                    }
                }
            }
        }
    }
    None
}

/// 扫描 Windows 11 记事本当前实时打开的标签页路径池（按修改时间倒序，零阻塞）
pub fn read_notepad_tabstate_paths() -> Vec<String> {
    let Ok(local_app) = std::env::var("LOCALAPPDATA") else {
        return Vec::new();
    };
    let dir = PathBuf::from(local_app)
        .join("Packages")
        .join("Microsoft.WindowsNotepad_8wekyb3d8bbwe")
        .join("LocalState")
        .join("TabState");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_str()?.to_ascii_lowercase();
            if !name.ends_with(".bin") || name.ends_with(".0.bin") || name.ends_with(".1.bin") {
                return None;
            }
            let meta = e.metadata().ok()?;
            if meta.len() < 16 || meta.len() > 2 * 1024 * 1024 {
                return None;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((mtime, p))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (_, path) in files.into_iter().take(64) {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Some(doc_path) = parse_notepad_tabstate_bin(&bytes) {
                let k = normalize_path_key(&doc_path);
                if seen.insert(k) {
                    out.push(doc_path);
                }
            }
        }
    }
    out
}

/// 解析 Sublime Text Session 文件中的已打开文件/项目目录路径
fn read_sublime_session_paths() -> Vec<String> {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return Vec::new();
    };
    let candidates = [
        PathBuf::from(&appdata).join("Sublime Text").join("Local").join("Auto Save Session.sublime_session"),
        PathBuf::from(&appdata).join("Sublime Text").join("Local").join("Session.sublime_session"),
        PathBuf::from(&appdata).join("Sublime Text 3").join("Local").join("Auto Save Session.sublime_session"),
        PathBuf::from(&appdata).join("Sublime Text 3").join("Local").join("Session.sublime_session"),
    ];
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for sess_path in candidates {
        let Ok(meta) = std::fs::metadata(&sess_path) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > 8 * 1024 * 1024 {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&sess_path) else {
            continue;
        };
        // Sublime session 路径格式："/C/repo/Tools3000/README.md" 或 "C:\\repo\\..."
        for needle in ["\"file\": \"", "\"path\": \""] {
            let mut rest = raw.as_str();
            while let Some(pos) = rest.find(needle) {
                let after = &rest[pos + needle.len()..];
                let Some(end) = after.find('"') else {
                    break;
                };
                let val = &after[..end];
                rest = &after[end + 1..];
                let converted = if val.len() >= 4
                    && val.as_bytes()[0] == b'/'
                    && val.as_bytes()[1].is_ascii_alphabetic()
                    && val.as_bytes()[2] == b'/'
                {
                    let drv = (val.as_bytes()[1] as char).to_ascii_uppercase();
                    format!("{drv}:\\{}", &val[3..].replace('/', "\\"))
                } else {
                    val.replace("\\\\", "\\")
                };
                let norm = normalize_windows_path(&converted);
                if is_plausible_windows_abs_path(&norm) && seen.insert(normalize_path_key(&norm)) {
                    out.push(norm);
                }
            }
        }
    }
    out
}

/// 一次性快照：Windows Recent 最近打开的真实文件/目录索引（按修改时间倒序，零重复 COM 开销）
#[derive(Debug, Clone, Default)]
pub struct RecentDocumentEntry {
    pub path: String,
    pub is_dir: bool,
    pub file_name_lower: String,
    pub file_stem_lower: String,
    pub ext_lower: String,
}

impl RecentDocumentEntry {
    pub fn from_path(path: String, is_dir: bool) -> Option<Self> {
        let norm = normalize_windows_path(&path);
        if !is_plausible_windows_abs_path(&norm) {
            return None;
        }
        let p = Path::new(&norm);
        let name = p.file_name()?.to_str()?.trim().to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&name)
            .trim()
            .to_ascii_lowercase();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        Some(Self {
            path: norm,
            is_dir,
            file_name_lower: name,
            file_stem_lower: stem,
            ext_lower: ext,
        })
    }
}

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
    lnks.sort_by(|a, b| b.0.cmp(&a.0));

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

/// 工作区批量捕获共享上下文（按需采集 + 单次 COM/磁盘快照 + 会话级 IDE 配置缓存，毫秒级零重复开销）
#[derive(Debug, Default)]
pub struct WorkspaceCaptureContext {
    pub explorer_folders: HashMap<isize, String>,
    pub notepad_tab_paths: Vec<String>,
    pub sublime_paths: Vec<String>,
    pub recent_docs: Vec<RecentDocumentEntry>,
    pub vscode_storage_cache: HashMap<String, Vec<(String, i32)>>,
    pub jetbrains_cache: HashMap<String, Vec<String>>,
}

impl WorkspaceCaptureContext {
    /// 针对当前实际待捕获窗口进程名按需采集上下文，避免为未运行的软件做无用磁盘/COM 扫描，
    /// 并对同家族多开 IDE 窗口预热一次配置缓存（零重复解析 storage.json / recentProjects.xml）。
    pub fn snapshot_for_processes<'a, I>(process_names: I) -> Self
    where
        I: IntoIterator<Item = &'a str>,
    {
        let mut need_explorer = false;
        let mut need_notepad = false;
        let mut need_sublime = false;
        let mut need_recent = false;
        let mut vscode_dirs: HashSet<&'static str> = HashSet::new();
        let mut jb_prefixes: HashSet<&'static str> = HashSet::new();

        for proc_name in process_names {
            let lower = proc_name.trim().to_ascii_lowercase();
            if lower.is_empty() {
                continue;
            }
            if lower == "explorer.exe" {
                need_explorer = true;
                continue;
            }
            if let Some(spec) = lookup_vscode_spec(&lower) {
                vscode_dirs.insert(spec.appdata_dir);
                need_recent = true;
                continue;
            }
            if let Some(spec) = lookup_jetbrains_spec(&lower) {
                jb_prefixes.insert(spec.product_prefix);
                continue;
            }
            if lower == "notepad.exe" {
                need_notepad = true;
                need_recent = true;
                continue;
            }
            if lower == "sublime_text.exe" {
                need_sublime = true;
                need_recent = true;
                continue;
            }
            if !is_browser_process(&lower) {
                need_recent = true;
            }
        }

        let mut vscode_storage_cache = HashMap::with_capacity(vscode_dirs.len());
        for dir in vscode_dirs {
            vscode_storage_cache.insert(
                dir.to_string(),
                read_vscode_storage_candidates_from_appdata(dir),
            );
        }
        let mut jetbrains_cache = HashMap::with_capacity(jb_prefixes.len());
        for prefix in jb_prefixes {
            jetbrains_cache.insert(
                prefix.to_string(),
                read_jetbrains_candidates_from_appdata(prefix),
            );
        }

        Self {
            explorer_folders: if need_explorer {
                query_all_open_explorer_folders()
            } else {
                HashMap::new()
            },
            notepad_tab_paths: if need_notepad {
                read_notepad_tabstate_paths()
            } else {
                Vec::new()
            },
            sublime_paths: if need_sublime {
                read_sublime_session_paths()
            } else {
                Vec::new()
            },
            recent_docs: if need_recent {
                collect_windows_recent_documents()
            } else {
                Vec::new()
            },
            vscode_storage_cache,
            jetbrains_cache,
        }
    }
}

/// 从通用窗口标题中提取最可能的文档名（剥离产品名后缀、未保存星标/圆点、只读标记等）
pub fn extract_document_title_candidate(title: &str) -> String {
    let mut normalized = title.trim().to_string();
    if normalized.is_empty() {
        return String::new();
    }
    normalized = normalized.replace(" — ", " - ").replace(" – ", " - ");
    let mut parts: Vec<String> = normalized
        .split(" - ")
        .map(|seg| {
            let mut s = clean_title_segment(seg);
            for tail in [
                " (UNREGISTERED)",
                " (Read-Only)",
                " [Read-Only]",
                " (只读)",
                " [只读]",
                " [Compatibility Mode]",
                " [兼容模式]",
                " •",
                " *",
            ] {
                if let Some(stripped) = strip_suffix_ascii_ci(&s, tail) {
                    s = stripped.trim().to_string();
                }
            }
            s.trim_end_matches(['•', '●', '*', ' ']).trim().to_string()
        })
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return String::new();
    }
    // 去掉最右侧的应用品牌段（如 "Notepad" / "记事本" / "Typora" / "Word" / "Excel" / "WPS" / "Sublime Text"）
    if parts.len() >= 2 {
        parts.pop();
    }
    let first = parts.into_iter().next().unwrap_or_default();
    let lower = first.to_ascii_lowercase();
    if lower.is_empty()
        || lower == "untitled"
        || lower.starts_with("untitled ")
        || lower == "无标题"
        || lower.starts_with("无标题")
        || lower == "new tab"
        || lower == "新标签页"
        || lower == "document1"
        || lower == "文档1"
        || lower == "book1"
        || lower == "工作簿1"
        || lower == "新建文本文档"
        || lower.starts_with("新建文本文档")
    {
        return String::new();
    }
    first
}

/// 从窗口标题直接提取内嵌的 Windows 绝对路径（如 Notepad++ / WPS / EditPlus / 终端标题）
pub fn extract_abs_path_from_title(title: &str, verify_disk_exists: bool) -> Option<String> {
    let trimmed = title.trim();
    if trimmed.len() < 4 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        let is_drive = bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/');
        if !is_drive {
            continue;
        }
        // 前导字符不能是字母或数字（避免把 URL / 协议名误认为盘符）
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        let slice = &trimmed[i..];
        let mut end = slice.len();
        for sep in [" - ", " — ", " – ", "]", ")", "\"", "|", "*"] {
            if let Some(pos) = slice.find(sep) {
                end = end.min(pos);
            }
        }
        let candidate = normalize_windows_path(slice[..end].trim());
        if is_plausible_windows_abs_path(&candidate)
            && (!verify_disk_exists || Path::new(&candidate).exists())
        {
            return Some(candidate);
        }
    }
    None
}

fn extension_affinity_bonus(process_name: &str, ext_lower: &str) -> i32 {
    if ext_lower.is_empty() {
        return 0;
    }
    let proc_lower = process_name.to_ascii_lowercase();
    let preferred: &[&str] = match proc_lower.as_str() {
        "notepad.exe" | "notepad++.exe" => &["txt", "csv", "log", "md", "json", "ini", "xml", "yaml", "yml", "cfg", "conf", "ps1", "bat", "cmd"],
        "typora.exe" | "obsidian.exe" => &["md", "markdown", "txt"],
        "winword.exe" => &["docx", "doc", "rtf", "odt", "txt"],
        "excel.exe" => &["xlsx", "xls", "xlsm", "xlsb", "csv"],
        "powerpnt.exe" => &["pptx", "ppt", "ppsx"],
        "wps.exe" | "et.exe" | "wpp.exe" => &["docx", "doc", "wps", "xlsx", "xls", "et", "pptx", "ppt", "dps", "pdf"],
        "acrobat.exe" | "acrord32.exe" | "foxitpdfreader.exe" | "sumatrapdf.exe" => &["pdf", "epub", "xps", "djvu"],
        "mspaint.exe" | "photos.exe" | "photoshop.exe" => &["png", "jpg", "jpeg", "bmp", "webp", "psd", "svg", "gif"],
        "devenv.exe" => &["sln", "slnx", "csproj", "vcxproj"],
        _ => &[],
    };
    if preferred.iter().any(|&e| e == ext_lower) {
        120
    } else {
        0
    }
}

/// 纯逻辑：结合窗口标题与候选文档路径列表（优先应用自身实时路径池，其次 Windows Recent）反推精确文件路径
pub fn match_document_from_candidates(
    process_name: &str,
    title: &str,
    direct_paths: &[String],
    recent_docs: &[RecentDocumentEntry],
    verify_disk_exists: bool,
) -> Option<String> {
    let doc_candidate = extract_document_title_candidate(title);
    if doc_candidate.is_empty() {
        return None;
    }
    let cand_lower = doc_candidate.to_ascii_lowercase();
    let mut best: Option<(i32, String)> = None;

    let mut score_entry = |entry: &RecentDocumentEntry, source_bonus: i32, recency_rank: usize| {
        if entry.is_dir {
            return;
        }
        let match_score = if entry.file_name_lower == cand_lower {
            1000
        } else if !entry.file_stem_lower.is_empty() && entry.file_stem_lower == cand_lower {
            760
        } else {
            return;
        };
        if verify_disk_exists && !Path::new(&entry.path).is_file() {
            return;
        }
        let ext_bonus = extension_affinity_bonus(process_name, &entry.ext_lower);
        let recency_bonus = 64i32.saturating_sub(recency_rank.min(64) as i32);
        let total = match_score + source_bonus + ext_bonus + recency_bonus;
        if best.as_ref().map_or(true, |(bs, _)| total > *bs) {
            best = Some((total, entry.path.clone()));
        }
    };

    for (idx, p) in direct_paths.iter().enumerate() {
        if let Some(ent) = RecentDocumentEntry::from_path(p.clone(), false) {
            score_entry(&ent, 240, idx);
        }
    }
    for (idx, ent) in recent_docs.iter().enumerate() {
        score_entry(ent, 0, idx);
    }

    best.map(|(_, p)| p)
}

fn is_non_document_binary_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".exe")
        || lower.ends_with(".dll")
        || lower.ends_with(".sys")
        || lower.ends_with(".msi")
}

fn is_noise_cli_flag(tok: &str) -> bool {
    let lower = tok.to_ascii_lowercase();
    lower.starts_with("--type=")
        || lower.starts_with("--user-data-dir")
        || lower.starts_with("--crash-reporter")
        || lower.starts_with("--ms-enable-electron")
        || lower.starts_with("--inspect")
        || lower.starts_with("--remote-debugging")
        || lower.starts_with("--gpu-")
        || lower.starts_with("--mojo-")
        || lower.starts_with("--field-trial")
        || lower.starts_with("--enable-features")
        || lower.starts_with("--disable-features")
        || lower.starts_with("--lang=")
        || lower.starts_with("/prefetch:")
        || lower.starts_with("/session:")
        || lower.starts_with("-session:")
        || lower == "--no-startup-window"
        || lower == "--flag-switches-begin"
        || lower == "--flag-switches-end"
        || lower == "-embedding"
        || lower == "/embedding"
        || lower == "--nolazy"
        || lower == "--no-sandbox"
}

fn extract_dir_arg(raw_args: &str) -> Option<String> {
    let tokens = split_windows_cli_tokens(raw_args);
    for (i, tok) in tokens.iter().enumerate() {
        if tok == "-d" || tok.eq_ignore_ascii_case("--startingDirectory") {
            if let Some(next) = tokens.get(i + 1) {
                let norm = normalize_windows_path(next);
                if is_plausible_windows_abs_path(&norm) {
                    return Some(norm);
                }
            }
        }
        if tok.starts_with('-') || tok.starts_with('/') {
            continue;
        }
        let norm = normalize_windows_path(tok);
        if is_plausible_windows_abs_path(&norm) {
            return Some(norm);
        }
    }
    None
}

/// 从命令行提取真实存在的目标路径（目录、`.code-workspace` 或任意具体文档文件，过滤内部噪声标志）
pub fn extract_target_path_from_cli(raw_args: &str, verify_disk_exists: bool) -> Option<String> {
    let tokens = split_windows_cli_tokens(raw_args);
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok == "-d"
            || tok.eq_ignore_ascii_case("--startingDirectory")
            || tok.eq_ignore_ascii_case("--folder-uri")
            || tok.eq_ignore_ascii_case("--file-uri")
        {
            if let Some(next) = tokens.get(i + 1) {
                let candidate = if next.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
                    decode_file_uri_to_windows_path(next)
                } else {
                    let n = normalize_windows_path(next);
                    if is_plausible_windows_abs_path(&n) {
                        Some(n)
                    } else {
                        None
                    }
                };
                if let Some(p) = candidate {
                    if !is_non_document_binary_path(&p)
                        && (!verify_disk_exists || Path::new(&p).exists())
                    {
                        return Some(p);
                    }
                }
            }
            i += 2;
            continue;
        }
        if is_noise_cli_flag(tok) || tok.starts_with('-') || tok.starts_with('/') {
            i += 1;
            continue;
        }
        let candidate = if tok.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
            decode_file_uri_to_windows_path(tok)
        } else {
            let n = normalize_windows_path(tok);
            if is_plausible_windows_abs_path(&n) {
                Some(n)
            } else {
                None
            }
        };
        if let Some(p) = candidate {
            if !is_non_document_binary_path(&p)
                && (!verify_disk_exists || Path::new(&p).exists())
            {
                return Some(p);
            }
        }
        i += 1;
    }
    None
}

/// 兼容旧名：提取项目/文档路径
#[allow(dead_code)]
pub fn extract_project_path_from_cli(raw_args: &str, verify_disk_exists: bool) -> Option<String> {
    extract_target_path_from_cli(raw_args, verify_disk_exists)
}

/// 剥离 Electron/Chromium/UWP/Win11 记事本内部噪声标志，保留有意义的启动参数
pub fn sanitize_cli_args_for_storage(process_name: &str, raw_args: &str) -> String {
    let trimmed = raw_args.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let tokens = split_windows_cli_tokens(trimmed);
    let has_noise = tokens.iter().any(|t| is_noise_cli_flag(t));
    if !has_noise {
        return trimmed.to_string();
    }
    // 对 VS Code / Electron 类应用，若只剩内部噪声标志则清空（交由 projectPath 驱动精准启动）
    if is_vscode_family_process(process_name) {
        return String::new();
    }
    let kept: Vec<String> = tokens
        .into_iter()
        .filter(|t| !is_noise_cli_flag(t))
        .map(|t| {
            if t.contains(' ') {
                format!("\"{t}\"")
            } else {
                t
            }
        })
        .collect();
    kept.join(" ")
}

/// 将易失效的 WindowsApps 版本化沙箱路径规范化为稳定系统执行别名（防商店升级后路径失效，且完整支持文件/目录参数）
pub fn normalize_launch_executable(exe_path: &str, process_name: &str) -> String {
    let exe_trimmed = exe_path.trim();
    let exe_lower = exe_trimmed.to_ascii_lowercase();
    let proc_lower = process_name.trim().to_ascii_lowercase();

    let is_store_notepad = proc_lower == "notepad.exe"
        && (exe_lower.is_empty() || exe_lower.contains("\\windowsapps\\microsoft.windowsnotepad"));
    if is_store_notepad {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let sys_notepad = format!("{}\\System32\\notepad.exe", windir.trim_end_matches('\\'));
        if Path::new(&sys_notepad).exists() {
            return sys_notepad;
        }
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let alias = format!(
                "{}\\Microsoft\\WindowsApps\\notepad.exe",
                local_app.trim_end_matches('\\')
            );
            if Path::new(&alias).exists() {
                return alias;
            }
        }
        return "notepad.exe".to_string();
    }

    let is_store_wt = proc_lower == "windowsterminal.exe"
        && exe_lower.contains("\\windowsapps\\microsoft.windowsterminal");
    if is_store_wt {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let alias = format!(
                "{}\\Microsoft\\WindowsApps\\wt.exe",
                local_app.trim_end_matches('\\')
            );
            if Path::new(&alias).exists() {
                return alias;
            }
        }
    }

    exe_trimmed.to_string()
}

// ─────────────────────────────────────────────────────────────────────────────
// 5. 顶层统一解析入口（供捕获工作区、前端展示与单项/整组启动共享单一事实源）
// ─────────────────────────────────────────────────────────────────────────────

pub fn derive_base_friendly_app_name(process_name: &str, title: &str) -> String {
    if let Some(spec) = lookup_vscode_spec(process_name) {
        return spec.display_name.to_string();
    }
    if let Some(spec) = lookup_jetbrains_spec(process_name) {
        return spec.display_name.to_string();
    }
    let stem = Path::new(process_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(process_name)
        .trim();
    match stem.to_ascii_lowercase().as_str() {
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "firefox" => "Mozilla Firefox".to_string(),
        "explorer" => "File Explorer".to_string(),
        "wechat" | "weixin" => "微信".to_string(),
        "windowsterminal" => "Windows Terminal".to_string(),
        "notepad" => "Notepad".to_string(),
        "notepad++" => "Notepad++".to_string(),
        "sublime_text" => "Sublime Text".to_string(),
        "winword" => "Microsoft Word".to_string(),
        "excel" => "Microsoft Excel".to_string(),
        "powerpnt" => "Microsoft PowerPoint".to_string(),
        "devenv" => "Visual Studio".to_string(),
        "applicationframehost" => {
            let t = title.trim();
            if !t.is_empty() {
                t.to_string()
            } else {
                "Windows App".to_string()
            }
        }
        "" => {
            let t = title.trim();
            if !t.is_empty() {
                t.to_string()
            } else {
                "Application".to_string()
            }
        }
        _ => stem.to_string(),
    }
}

fn is_browser_process(process_name: &str) -> bool {
    let lower = process_name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "chrome.exe" | "msedge.exe" | "firefox.exe" | "brave.exe" | "opera.exe" | "vivaldi.exe" | "arc.exe"
    )
}

/// 兼容单参数入口：无共享上下文时按需退化
#[allow(dead_code)]
pub fn resolve_captured_window_target(
    hwnd: HWND,
    process_name: &str,
    title: &str,
    raw_args: &str,
    explorer_folders: &HashMap<isize, String>,
) -> ResolvedWorkspaceTarget {
    let ctx = WorkspaceCaptureContext {
        explorer_folders: explorer_folders.clone(),
        ..Default::default()
    };
    resolve_captured_window_target_with_context(hwnd, process_name, title, raw_args, &ctx)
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
    if is_explorer_folder_window(hwnd, process_name) {
        if let Some(folder) = ctx.explorer_folders.get(&(hwnd.0 as isize)) {
            let norm = normalize_windows_path(folder);
            if !norm.is_empty() {
                let leaf = extract_project_leaf_name(&norm);
                return ResolvedWorkspaceTarget {
                    entry_kind: "folder",
                    launch_args: quote_windows_path_arg(&norm),
                    match_token: normalize_path_key(&norm),
                    display_name: leaf,
                    project_path: norm,
                };
            }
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
                match_token: leaf.to_ascii_lowercase(),
                display_name: display,
                project_path: proj,
            };
        }

        return ResolvedWorkspaceTarget {
            entry_kind: "app",
            project_path: String::new(),
            display_name: base_name,
            launch_args: sanitize_cli_args_for_storage(process_name, raw_args),
            match_token: String::new(),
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
                match_token: leaf.to_ascii_lowercase(),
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
                match_token: leaf.to_ascii_lowercase(),
                display_name: display,
                project_path: doc_path,
            };
        }

        return ResolvedWorkspaceTarget {
            entry_kind: "app",
            project_path: String::new(),
            display_name: base_name,
            launch_args: String::new(),
            match_token: String::new(),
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
            match_token: leaf.to_ascii_lowercase(),
        };
    }

    ResolvedWorkspaceTarget {
        entry_kind: "app",
        project_path: String::new(),
        display_name: base_name,
        launch_args: clean_args,
        match_token: String::new(),
    }
}

/// 根据工作区条目构造实际执行启动的 `(exe_path, args)`：
/// - 文件夹条目：规范化为 `%WINDIR%\explorer.exe` + 真实文件夹路径参数
/// - Store 应用执行别名规范化（Win11 Notepad -> System32\notepad.exe，Windows Terminal -> wt.exe）
/// - IDE / 文档 / 带 `project_path` 应用：自动清洗过期 `/SESSION:` 与噪声标志，精准传入真实文件/项目路径参数
pub fn build_effective_launch_command(entry: &WorkspaceAppEntry) -> (String, String) {
    let proj = effective_entry_project_path(entry);
    if is_folder_workspace_entry(entry) {
        let explorer_exe = resolve_windows_explorer_exe();
        let args = if !proj.is_empty() {
            quote_windows_path_arg(&proj)
        } else {
            entry.args.trim().to_string()
        };
        return (explorer_exe, args);
    }

    let exe = normalize_launch_executable(&entry.exe_path, &entry.process_name);
    let clean_raw_args = sanitize_cli_args_for_storage(&entry.process_name, &entry.args);
    if !proj.is_empty() {
        let proc_lower = entry.process_name.to_ascii_lowercase();
        let is_wt = proc_lower == "windowsterminal.exe"
            || exe.to_ascii_lowercase().ends_with("\\wt.exe");
        if clean_raw_args.is_empty() {
            let built = if is_wt {
                format!("-d {}", quote_windows_path_arg(&proj))
            } else {
                quote_windows_path_arg(&proj)
            };
            return (exe, built);
        }
        // 若用户显式保留了旧噪声参数或未包含精准的 project_path，确保把精准文件/项目路径注入启动参数
        let norm_proj_lower = proj.to_ascii_lowercase();
        if !clean_raw_args.to_ascii_lowercase().contains(&norm_proj_lower) {
            if is_wt {
                return (
                    exe,
                    format!("-d {} {}", quote_windows_path_arg(&proj), clean_raw_args),
                );
            }
            return (exe, quote_windows_path_arg(&proj));
        }
    }
    (exe, clean_raw_args)
}

/// 校验某个运行中的窗口标题是否与目标项目目录或文档文件叶名称精准匹配（防多开 VS Code / JetBrains / Notepad / Typora / Word 串窗）
pub fn window_title_matches_project(window_title: &str, project_path: &str) -> bool {
    let leaf = extract_project_leaf_name(project_path);
    if leaf.is_empty() {
        return false;
    }
    let leaf_lower = leaf.to_ascii_lowercase();
    let stem_lower = Path::new(&leaf)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && *s != leaf_lower);

    let matches_token = |seg: &str| -> bool {
        let s = seg.to_ascii_lowercase();
        if s == leaf_lower {
            return true;
        }
        if let Some(ref stem) = stem_lower {
            if s == *stem {
                return true;
            }
        }
        false
    };

    let title_segs = extract_vscode_title_project_candidates(window_title);
    if title_segs.iter().any(|seg| matches_token(seg)) {
        return true;
    }
    // 兼容通用文档窗口首段 "<filename> - <App>"（含隐藏扩展名与未保存星标/圆点）
    let doc_seg = extract_document_title_candidate(window_title);
    if !doc_seg.is_empty() && matches_token(&doc_seg) {
        return true;
    }
    // 兼容 JetBrains 首段 "<Project> - <File>" 或多段标题直接包含项目/文件名
    let normalized = window_title
        .trim()
        .replace(" — ", " - ")
        .replace(" – ", " - ");
    normalized
        .split(" - ")
        .map(clean_title_segment)
        .any(|seg| matches_token(&seg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_uris_with_utf8_chinese_and_unc() {
        assert_eq!(
            decode_file_uri_to_windows_path("file:///c%3A/repo/Tools3000"),
            Some(r"C:\repo\Tools3000".to_string())
        );
        assert_eq!(
            decode_file_uri_to_windows_path(
                "file:///D:/%E9%A1%B9%E7%9B%AE/%E5%B7%A5%E4%BD%9C%E5%8C%BA%20A/"
            ),
            Some(r"D:\项目\工作区 A".to_string())
        );
        assert_eq!(
            decode_file_uri_to_windows_path("file://fileserver/team/share%20docs/"),
            Some(r"\\fileserver\team\share docs".to_string())
        );
        assert_eq!(
            decode_file_uri_to_windows_path("file:///c%3A/"),
            Some(r"C:\".to_string())
        );
        assert_eq!(decode_file_uri_to_windows_path("https://example.com"), None);
    }

    #[test]
    fn resolves_multi_window_vscode_projects_without_cross_matching() {
        let storage_raw = r#"{
            "windowsState": {
                "openedWindows": [
                    { "folder": "file:///c%3A/repo/Tools3000" },
                    { "folder": "file:///c%3A/repo/SBOTerminal" },
                    { "workspace": { "configPath": "file:///d%3A/work/portal.code-workspace" } }
                ],
                "lastActiveWindow": { "folder": "file:///c%3A/repo/Tools3000" }
            },
            "profileAssociations": {
                "workspaces": {
                    "file:///c%3A/repo/LegacyArchive": "__default__profile__",
                    "file:///d%3A/%E6%B5%8B%E8%AF%95%E9%A1%B9%E7%9B%AE": "__default__profile__"
                }
            }
        }"#;
        let root = parse_json(storage_raw).expect("valid storage.json");
        let pool = collect_vscode_storage_candidates(&root);

        assert_eq!(
            match_vscode_project_from_candidates(
                "tools3000_redacted.log - Tools3000 - Visual Studio Code",
                &pool,
                false
            ),
            Some(r"C:\repo\Tools3000".to_string())
        );
        assert_eq!(
            match_vscode_project_from_candidates(
                "● main.ts - SBOTerminal - Visual Studio Code [Administrator]",
                &pool,
                false
            ),
            Some(r"C:\repo\SBOTerminal".to_string())
        );
        assert_eq!(
            match_vscode_project_from_candidates(
                "index.tsx - portal (Workspace) - Cursor",
                &pool,
                false
            ),
            Some(r"D:\work\portal.code-workspace".to_string())
        );
        assert_eq!(
            match_vscode_project_from_candidates(
                "README.md - 测试项目 - Antigravity",
                &pool,
                false
            ),
            Some(r"D:\测试项目".to_string())
        );
    }

    #[test]
    fn parses_jetbrains_recent_projects_and_expands_user_home() {
        let xml = r#"
            <application>
              <component name="RecentProjectsManager">
                <option name="additionalInfo">
                  <map>
                    <entry key="$USER_HOME$/IdeaProjects/order-service" />
                    <entry key="C:/repo/Tools3000" />
                  </map>
                </option>
              </component>
            </application>
        "#;
        let paths = parse_jetbrains_recent_projects_xml(xml, r"C:\Users\alice");
        assert_eq!(
            paths,
            vec![
                r"C:\Users\alice\IdeaProjects\order-service".to_string(),
                r"C:\repo\Tools3000".to_string()
            ]
        );
        assert_eq!(
            match_jetbrains_project_from_candidates(
                "order-service – OrderController.java - IntelliJ IDEA",
                &paths,
                false
            ),
            Some(r"C:\Users\alice\IdeaProjects\order-service".to_string())
        );
    }

    #[test]
    fn builds_clean_launch_commands_for_folder_and_ide_projects() {
        let mut folder_entry = WorkspaceAppEntry {
            entry_kind: "folder".to_string(),
            project_path: r"C:\repo\Tools3000".to_string(),
            exe_path: r"C:\Windows\explorer.exe".to_string(),
            args: String::new(),
            process_name: "explorer.exe".to_string(),
            app_name: "Tools3000".to_string(),
            title_hint: "Tools3000".to_string(),
            aumid: String::new(),
            icon_data_url: String::new(),
            monitor_id: String::new(),
            monitor_friendly: String::new(),
            monitor_orientation: None,
            monitor_index: None,
            zone_index: None,
            zone_indices: Vec::new(),
            rel_rect: None,
            rect: None,
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };
        let (exe, args) = build_effective_launch_command(&folder_entry);
        assert!(exe.to_ascii_lowercase().ends_with("explorer.exe"));
        assert_eq!(args, r#""C:\repo\Tools3000""#);

        // 根目录 C:\ 不得产生 `"C:\"` 转义陷阱
        folder_entry.project_path = r"C:\".to_string();
        let (_, root_args) = build_effective_launch_command(&folder_entry);
        assert_eq!(root_args, r"C:\");

        // VS Code 具体项目启动命令
        let code_entry = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: r"C:\repo\Tools3000".to_string(),
            exe_path: r"C:\Users\test\AppData\Local\Programs\Microsoft VS Code\Code.exe".to_string(),
            args: String::new(),
            process_name: "Code.exe".to_string(),
            app_name: "Visual Studio Code · Tools3000".to_string(),
            title_hint: "main.rs - Tools3000 - Visual Studio Code".to_string(),
            ..folder_entry
        };
        let (c_exe, c_args) = build_effective_launch_command(&code_entry);
        assert!(c_exe.ends_with("Code.exe"));
        assert_eq!(c_args, r#""C:\repo\Tools3000""#);
        assert!(window_title_matches_project(
            "lib.rs - Tools3000 - Visual Studio Code",
            &code_entry.project_path
        ));
        assert!(!window_title_matches_project(
            "app.ts - SBOTerminal - Visual Studio Code",
            &code_entry.project_path
        ));
    }

    #[test]
    fn real_machine_vscode_or_antigravity_storage_if_present_parses_cleanly() {
        // 实机非破坏性验证：若本机存在 Code 或 Antigravity storage.json，解析绝不失败且产出有效 Windows 路径
        for product in ["Code", "Antigravity"] {
            let pool = read_vscode_storage_candidates_from_appdata(product);
            for (path, prio) in &pool {
                assert!(
                    is_plausible_windows_abs_path(path),
                    "invalid decoded path from {product}: {path}"
                );
                assert!((1..=5).contains(prio));
            }
        }
    }

    fn encode_base64_for_test(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            let b0 = bytes[i] as u32;
            let b1 = if i + 1 < bytes.len() { bytes[i + 1] as u32 } else { 0 };
            let b2 = if i + 2 < bytes.len() { bytes[i + 2] as u32 } else { 0 };
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
            out.push(if i + 1 < bytes.len() {
                TABLE[((triple >> 6) & 0x3F) as usize] as char
            } else {
                '='
            });
            out.push(if i + 2 < bytes.len() {
                TABLE[(triple & 0x3F) as usize] as char
            } else {
                '='
            });
            i += 3;
        }
        out
    }

    fn encode_leb128_for_test(mut v: usize, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    #[test]
    fn decodes_win11_notepad_session_arg_and_tabstate_bin_with_unicode() {
        let sample_path = r"C:\repo\Tools3000\文档\benchmark_records.csv";
        let utf16: Vec<u16> = sample_path.encode_utf16().collect();

        // 1. Win11 Store Notepad /SESSION:<base64> (16B GUID + 0x01 + LEB128 len + UTF-16LE)
        let mut session_raw = vec![0x11u8; 16];
        session_raw.push(0x01);
        encode_leb128_for_test(utf16.len(), &mut session_raw);
        for u in &utf16 {
            session_raw.extend_from_slice(&u.to_le_bytes());
        }
        let cli = format!(r"/SESSION:{}", encode_base64_for_test(&session_raw));
        assert_eq!(decode_notepad_session_arg(&cli), Some(sample_path.to_string()));

        // 2. TabState/*.bin 魔数 4E 50 00 01 + LEB128 len + UTF-16LE
        let mut tab_bin = vec![0x4Eu8, 0x50, 0x00, 0x01];
        encode_leb128_for_test(utf16.len(), &mut tab_bin);
        for u in &utf16 {
            tab_bin.extend_from_slice(&u.to_le_bytes());
        }
        tab_bin.extend_from_slice(&[0x00, 0x01, 0x02, 0x03]);
        assert_eq!(parse_notepad_tabstate_bin(&tab_bin), Some(sample_path.to_string()));

        // 非法魔数必须拒绝
        assert_eq!(parse_notepad_tabstate_bin(&[0x00, 0x00, 0x00, 0x00]), None);
    }

    #[test]
    fn resolves_documents_from_cli_title_recent_and_truncated_ide_titles() {
        // 1. CLI 文档路径提取（过滤 .exe 与噪声标志）
        assert_eq!(
            extract_target_path_from_cli(
                r#"--no-sandbox "C:\repo\Tools3000\.agents\PROJECT_MEMORY.md""#,
                false
            ),
            Some(r"C:\repo\Tools3000\.agents\PROJECT_MEMORY.md".to_string())
        );
        assert_eq!(
            extract_target_path_from_cli(r#""C:\Windows\System32\cmd.exe""#, false),
            None
        );

        // 2. 标题直接嵌绝对路径（如 Notepad++）
        assert_eq!(
            extract_abs_path_from_title(
                r"*C:\repo\Tools3000\README.md - Notepad++",
                false
            ),
            Some(r"C:\repo\Tools3000\README.md".to_string())
        );

        // 3. 通用文档候选匹配：精确匹配 > 隐藏扩展名 stem + 扩展名亲和度，忽略 Untitled/无标题
        let recent = vec![
            RecentDocumentEntry::from_path(r"D:\notes\report.docx".to_string(), false).unwrap(),
            RecentDocumentEntry::from_path(r"D:\notes\report.pdf".to_string(), false).unwrap(),
            RecentDocumentEntry::from_path(r"C:\repo\Tools3000\notes.txt".to_string(), false).unwrap(),
        ];
        assert_eq!(
            match_document_from_candidates("WINWORD.EXE", "report - Word", &[], &recent, false),
            Some(r"D:\notes\report.docx".to_string())
        );
        assert_eq!(
            match_document_from_candidates("notepad.exe", "*notes.txt - 记事本", &[], &recent, false),
            Some(r"C:\repo\Tools3000\notes.txt".to_string())
        );
        assert_eq!(
            match_document_from_candidates("notepad.exe", "无标题 - 记事本", &[], &recent, false),
            None
        );

        // 4. Antigravity 截断尾段 "Tools3000 - Tools3000 - A..."
        let pool = vec![
            (r"C:\repo\Tools3000".to_string(), 3i32),
            (r"C:\repo\OtherApp".to_string(), 2i32),
        ];
        assert_eq!(
            match_vscode_project_from_candidates("Tools3000 - Tools3000 - A...", &pool, false),
            Some(r"C:\repo\Tools3000".to_string())
        );

        // 5. 噪声 CLI 标志清洗
        assert_eq!(
            sanitize_cli_args_for_storage("chrome.exe", "--no-startup-window /prefetch:5"),
            ""
        );
        assert_eq!(
            sanitize_cli_args_for_storage("notepad.exe", "/SESSION:AQIDBA=="),
            ""
        );
    }

    #[test]
    fn self_heals_legacy_store_notepad_workspace_entries_on_launch() {
        let sample_path = r"C:\repo\Tools3000\notes.txt";
        let utf16: Vec<u16> = sample_path.encode_utf16().collect();
        let mut session_raw = vec![0x22u8; 16];
        session_raw.push(0x01);
        encode_leb128_for_test(utf16.len(), &mut session_raw);
        for u in &utf16 {
            session_raw.extend_from_slice(&u.to_le_bytes());
        }

        let legacy_entry = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: String::new(), // 旧工作区尚未保存 project_path
            exe_path: r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2609.11.0_x64__8wekyb3d8bbwe\Notepad\Notepad.exe".to_string(),
            args: format!("/SESSION:{}", encode_base64_for_test(&session_raw)),
            process_name: "Notepad.exe".to_string(),
            app_name: "Notepad".to_string(),
            title_hint: "notes.txt - 记事本".to_string(),
            aumid: String::new(),
            icon_data_url: String::new(),
            monitor_id: String::new(),
            monitor_friendly: String::new(),
            monitor_orientation: None,
            monitor_index: None,
            zone_index: None,
            zone_indices: Vec::new(),
            rel_rect: None,
            rect: None,
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };

        assert_eq!(effective_entry_project_path(&legacy_entry), sample_path);
        let (exe, args) = build_effective_launch_command(&legacy_entry);
        assert!(
            exe.to_ascii_lowercase().ends_with("notepad.exe")
                && !exe.to_ascii_lowercase().contains("microsoft.windowsnotepad_"),
            "store notepad should normalize away from versioned WindowsApps path, got {exe}"
        );
        assert_eq!(args, format!("\"{sample_path}\""));
        assert!(window_title_matches_project("notes.txt - 记事本", sample_path));
        assert!(window_title_matches_project("notes - 记事本", sample_path));
        assert!(!window_title_matches_project("other.txt - 记事本", sample_path));
    }

    #[test]
    fn chinese_and_multibyte_window_titles_never_panic_on_suffix_stripping() {
        // 精准复现历史上 5 次实机 CrashDump (0xc0000409):
        // 当中文窗口标题字节长度 > 后缀长度 (11/12/13/16 bytes) 且差值落在 3 字节汉字中间时，
        // clean_title_segment 严禁发生 UTF-8 char-boundary panic。
        let adversarial_titles = [
            "点捕获工作区很卡啥情况 - Tools3000 - Antigravity",
            "关于我们与系统设置说明文档 - Visual Studio Code",
            "中文项目名称测试一 - 需求评审纪要 (工作区) - Cursor",
            "中文项目名称测试一二 - 架构方案 (Workspace) - Antigravity",
            "中文项目名称测试一二三 - 管理员权限测试 [管理员] - Code",
            "● 未保存中文设计方案文档 [WSL: Ubuntu] - Tools3000 - Visual Studio Code",
            "日本語ドキュメントと設定画面 - Antigravity",
            "한국어 프로젝트 작업 공간 설정 - Cursor",
            "工作区配置 (只读) • - 记事本",
            "我的报告2026 [兼容模式] - Word",
        ];

        for title in adversarial_titles {
            let vscode_segs = extract_vscode_title_project_candidates(title);
            assert!(!vscode_segs.is_empty(), "expected non-empty segments for '{title}'");
            let _doc = extract_document_title_candidate(title);
            let _matched = window_title_matches_project(title, r"C:\repo\Tools3000");
        }

        // 验证带真实后缀的中文段剥离精确无损
        assert_eq!(clean_title_segment("工具集项目 (工作区)"), "工具集项目");
        assert_eq!(clean_title_segment("工具集项目 (Workspace)"), "工具集项目");
        assert_eq!(clean_title_segment("工具集项目 [管理员]"), "工具集项目");
        assert_eq!(clean_title_segment("工具集项目 [WSL: Ubuntu]"), "工具集项目");

        // 验证 strip_suffix_ascii_ci / strip_prefix_ascii_ci 边界防护
        assert_eq!(strip_suffix_ascii_ci("中文测试长标题字符串", " (Workspace)"), None);
        assert_eq!(strip_suffix_ascii_ci("MyProj (workspace)", " (Workspace)"), Some("MyProj"));
        assert_eq!(strip_prefix_ascii_ci("中文参数", "/session:"), None);
        assert_eq!(strip_prefix_ascii_ci("/SESSION:abc123", "/session:"), Some("abc123"));
    }
}
