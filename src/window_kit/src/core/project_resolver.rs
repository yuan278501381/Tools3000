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
use windows::core::{Interface, GUID, PCWSTR, VARIANT};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, IServiceProvider, CLSCTX_ALL,
};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowserApp,
    SHGetPathFromIDListW, ShellWindows,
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
    if trimmed.len() < 7 || !trimmed[..7].eq_ignore_ascii_case("file://") {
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
    } else if body.len() >= 10 && body[..10].eq_ignore_ascii_case("localhost/") {
        rest = &body[10..];
    } else if body.len() >= 10 && body[..10].eq_ignore_ascii_case("localhost\\") {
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

/// 提取条目关联的有效目录路径（优先 project_path，其次从文件夹条目的 args 中提取）
pub fn effective_entry_project_path(entry: &WorkspaceAppEntry) -> String {
    let direct = normalize_windows_path(&entry.project_path);
    if !direct.is_empty() {
        return direct;
    }
    if entry.process_name.eq_ignore_ascii_case("explorer.exe")
        || entry.entry_kind.eq_ignore_ascii_case("folder")
    {
        if let Some(p) = extract_dir_arg(&entry.args) {
            return p;
        }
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
        let resolved = if raw.trim().len() >= 7 && raw.trim()[..7].eq_ignore_ascii_case("file://") {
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
        if s.len() > suffix.len()
            && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            s.truncate(s.len() - suffix.len());
            s = s.trim().to_string();
        }
    }
    // 剥离尾部远程/容器标签（如 "Tools3000 [WSL: Ubuntu]" -> "Tools3000"）
    if let Some(br_pos) = s.rfind(" [") {
        if s.ends_with(']') && br_pos > 0 {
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

    // 剥离尾部产品名段（如 "Visual Studio Code", "Cursor", "Antigravity"）
    if parts.len() >= 2 {
        let last_lower = parts.last().unwrap().to_ascii_lowercase();
        let is_product_tail = last_lower.contains("visual studio code")
            || last_lower == "code"
            || last_lower == "cursor"
            || last_lower == "windsurf"
            || last_lower == "antigravity"
            || last_lower == "vscodium"
            || last_lower == "trae"
            || last_lower.contains("insiders");
        if is_product_tail {
            parts.pop();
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
    let storage_path = PathBuf::from(appdata)
        .join(appdata_dir_name)
        .join("User")
        .join("globalStorage")
        .join("storage.json");
    let Ok(raw) = std::fs::read_to_string(&storage_path) else {
        return Vec::new();
    };
    let Ok(root) = parse_json(&raw) else {
        return Vec::new();
    };
    collect_vscode_storage_candidates(&root)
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
        if tok.starts_with('-') {
            continue;
        }
        let norm = normalize_windows_path(tok);
        if is_plausible_windows_abs_path(&norm) {
            return Some(norm);
        }
    }
    None
}

/// 从命令行提取真实存在的项目路径（过滤 Electron/Chromium 噪声标志）
pub fn extract_project_path_from_cli(raw_args: &str, verify_disk_exists: bool) -> Option<String> {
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
                let candidate = if next.len() >= 7 && next[..7].eq_ignore_ascii_case("file://") {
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
                    if !verify_disk_exists || Path::new(&p).exists() {
                        return Some(p);
                    }
                }
            }
            i += 2;
            continue;
        }
        if is_noise_cli_flag(tok) || tok.starts_with('-') {
            i += 1;
            continue;
        }
        let candidate = if tok.len() >= 7 && tok[..7].eq_ignore_ascii_case("file://") {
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
            if !verify_disk_exists
                || Path::new(&p).is_dir()
                || p.to_ascii_lowercase().ends_with(".code-workspace")
            {
                return Some(p);
            }
        }
        i += 1;
    }
    None
}

/// 剥离 Electron/Chromium 内部噪声标志，保留有意义的启动参数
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

/// 捕获窗口时的统一目标识别入口：
/// - 资源管理器 -> entry_kind="folder", project_path=激活目录, display_name=文件夹名, launch_args="\"<dir>\""
/// - VS Code / JetBrains / IDE -> entry_kind="app", project_path=具体项目路径, display_name="<IDE> · <项目名>", launch_args="\"<project>\""
/// - Windows Terminal / 其他应用 -> 清理噪声参数并尽可能提取工作目录
pub fn resolve_captured_window_target(
    hwnd: HWND,
    process_name: &str,
    title: &str,
    raw_args: &str,
    explorer_folders: &HashMap<isize, String>,
) -> ResolvedWorkspaceTarget {
    // 1. Windows 资源管理器真实文件夹识别
    if is_explorer_folder_window(hwnd, process_name) {
        if let Some(folder) = explorer_folders.get(&(hwnd.0 as isize)) {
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
        // 先检查是否从命令行直接带了具体项目目录 / .code-workspace
        let from_cli = extract_project_path_from_cli(raw_args, true);
        let project_path = if let Some(p) = from_cli {
            Some(p)
        } else {
            let candidates = read_vscode_storage_candidates_from_appdata(spec.appdata_dir);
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
        let from_cli = extract_project_path_from_cli(raw_args, true);
        let project_path = if let Some(p) = from_cli {
            Some(p)
        } else {
            let candidates = read_jetbrains_candidates_from_appdata(spec.product_prefix);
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

    // 4. 其他应用（如 Windows Terminal -d <dir> / Sublime / Typora 等）
    let from_cli = extract_project_path_from_cli(raw_args, true);
    let clean_args = sanitize_cli_args_for_storage(process_name, raw_args);
    if let Some(proj) = from_cli {
        let leaf = extract_project_leaf_name(&proj);
        let display = if !leaf.is_empty()
            && process_name.eq_ignore_ascii_case("windowsterminal.exe")
        {
            format!("{base_name} · {leaf}")
        } else {
            base_name
        };
        return ResolvedWorkspaceTarget {
            entry_kind: "app",
            project_path: proj,
            display_name: display,
            launch_args: clean_args,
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
/// - IDE / 带 `project_path` 应用：若 `args` 为空或未含项目路径，自动补齐精准项目路径参数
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

    let exe = entry.exe_path.trim().to_string();
    let raw_args = entry.args.trim();
    if !proj.is_empty() {
        let proc_lower = entry.process_name.to_ascii_lowercase();
        let is_wt = proc_lower == "windowsterminal.exe"
            || exe.to_ascii_lowercase().ends_with("\\wt.exe");
        if raw_args.is_empty() {
            let built = if is_wt {
                format!("-d {}", quote_windows_path_arg(&proj))
            } else {
                quote_windows_path_arg(&proj)
            };
            return (exe, built);
        }
        // 若用户显式保留了旧噪声参数或未包含新的 project_path，确保把精准项目路径注入启动参数
        let norm_proj_lower = proj.to_ascii_lowercase();
        if !raw_args.to_ascii_lowercase().contains(&norm_proj_lower) {
            if is_wt {
                return (exe, format!("-d {} {}", quote_windows_path_arg(&proj), raw_args));
            }
            if is_vscode_family_process(&entry.process_name)
                || lookup_jetbrains_spec(&entry.process_name).is_some()
            {
                return (exe, quote_windows_path_arg(&proj));
            }
        }
    }
    (exe, raw_args.to_string())
}

/// 校验某个运行中的窗口标题是否与 IDE 项目的叶名称精准匹配（防多开 VS Code / JetBrains 串窗）
pub fn window_title_matches_project(window_title: &str, project_path: &str) -> bool {
    let leaf = extract_project_leaf_name(project_path);
    if leaf.is_empty() {
        return false;
    }
    let leaf_lower = leaf.to_ascii_lowercase();
    let title_segs = extract_vscode_title_project_candidates(window_title);
    if title_segs
        .iter()
        .any(|seg| seg.to_ascii_lowercase() == leaf_lower)
    {
        return true;
    }
    // 兼容 JetBrains 首段 "<Project> - <File>" 或窗口标题直接包含项目目录名
    let normalized = window_title
        .trim()
        .replace(" — ", " - ")
        .replace(" – ", " - ");
    normalized
        .split(" - ")
        .map(clean_title_segment)
        .any(|seg| seg.to_ascii_lowercase() == leaf_lower)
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
                assert!((1..=4).contains(prio));
            }
        }
    }
}
