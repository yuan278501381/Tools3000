//! `ActionScriptRunner` — 动作流与快捷短语外部脚本安全管道执行器与本机解释器自动发现。
//!
//! 1:1 复刻 `main:src/core/commands/ActionScriptRunner.h`：
//! 1. 0 体积按需复用用户本机解释器 (`pwsh` / `powershell` / `node` / `python` / `ahk` / `custom`)；
//! 2. 自动跳过 WindowsApps 0 字节应用执行别名 stub（防止调用 `python.exe` 弹出应用商店）；
//! 3. 100% 静默 (`CREATE_NO_WINDOW` + `SW_HIDE`)，三对独立匿名管道并发读写 UTF-8
//!    `stdin` / `stdout` / `stderr`（父端剥离继承句柄防死锁，2MB 上限防 OOM）；
//! 4. 专属 `Job Object` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) + 超时强杀整棵派生进程树；
//! 5. 注入 `TOOLS3000_INPUT_FILE` / `TOOLS3000_OUTPUT_FILE` 临时文件双向回退（兼容 AHK 等 GUI 脚本），
//!    RAII 退出零残留清理。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::constants::{
    EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS, EXTERNAL_SCRIPT_MAX_PIPE_BYTES,
    EXTERNAL_SCRIPT_MAX_TIMEOUT_MS, EXTERNAL_SCRIPT_MIN_TIMEOUT_MS,
};

/// 外部脚本步骤执行规范（随 `WorkflowDefinition` 持久化至 `/workflows/items`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalScriptSpec {
    #[serde(default = "default_interpreter")]
    pub interpreter: String,
    #[serde(default)]
    pub interpreter_path: String,
    #[serde(default)]
    pub script_path: String,
    #[serde(default)]
    pub script_code: String,
    #[serde(default)]
    pub args: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u32,
    #[serde(default)]
    pub external_interpreter_path: String,
}

fn default_interpreter() -> String {
    "auto".to_string()
}

fn default_timeout_ms() -> u32 {
    EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS
}

impl Default for ExternalScriptSpec {
    fn default() -> Self {
        Self {
            interpreter: default_interpreter(),
            interpreter_path: String::new(),
            script_path: String::new(),
            script_code: String::new(),
            args: String::new(),
            timeout_ms: EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS,
            external_interpreter_path: String::new(),
        }
    }
}

/// 本机已安装解释器探测结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedInterpreter {
    pub id: String,
    pub label: String,
    pub path: String,
    pub available: bool,
}

/// 外部脚本管道执行结构化结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalScriptRunResult {
    pub success: bool,
    pub stdout_utf8: String,
    pub stderr_utf8: String,
    pub error: String,
    pub interpreter_used: String,
    pub exit_code: u32,
    pub elapsed_ms: u64,
    pub timed_out: bool,
}

/// 规范化外部脚本解释器标识。
pub fn normalize_external_interpreter(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pwsh" => "pwsh".to_string(),
        "powershell" => "powershell".to_string(),
        "node" => "node".to_string(),
        "python" => "python".to_string(),
        "ahk" => "ahk".to_string(),
        "custom" => "custom".to_string(),
        _ => "auto".to_string(),
    }
}

/// 钳位外部脚本超时毫秒数至安全区间 `[500, 30000]`。
pub const fn clamp_external_script_timeout_ms(timeout_ms: u32) -> u32 {
    if timeout_ms < EXTERNAL_SCRIPT_MIN_TIMEOUT_MS {
        EXTERNAL_SCRIPT_MIN_TIMEOUT_MS
    } else if timeout_ms > EXTERNAL_SCRIPT_MAX_TIMEOUT_MS {
        EXTERNAL_SCRIPT_MAX_TIMEOUT_MS
    } else {
        timeout_ms
    }
}

/// 提取有效自定义解释器路径（优先 `external_interpreter_path`，回退 `interpreter_path`）。
pub fn effective_external_interpreter_path(spec: &ExternalScriptSpec) -> String {
    let ext = spec.external_interpreter_path.trim();
    if !ext.is_empty() {
        ext.to_string()
    } else {
        spec.interpreter_path.trim().to_string()
    }
}

/// 校验解释器路径是否包含命令注入元字符或控制字符。
pub fn has_unsafe_interpreter_path_chars(raw_path: &str) -> bool {
    let mut trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed = &trimmed[1..trimmed.len() - 1];
    }
    if trimmed.is_empty() {
        return true;
    }
    trimmed.chars().any(|ch| {
        (ch as u32) < 0x20
            || ch == '\u{7F}'
            || matches!(
                ch,
                '&' | '|' | ';' | '<' | '>' | '^' | '`' | '$' | '"' | '\'' | '*' | '?' | '!'
            )
    })
}

/// 校验路径格式是否属于安全本地可执行路径（非 UNC、无 `..` 穿越、扩展名为 `.exe`/`.com`）。
pub fn is_safe_executable_path_syntax(expanded_unquoted: &str) -> bool {
    if expanded_unquoted.len() < 6 || has_unsafe_interpreter_path_chars(expanded_unquoted) {
        return false;
    }
    if expanded_unquoted.starts_with("\\\\") || expanded_unquoted.starts_with("//") {
        return false;
    }
    let bytes = expanded_unquoted.as_bytes();
    let has_drive = bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    if !has_drive {
        return false;
    }
    let p = Path::new(expanded_unquoted);
    if p.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "exe" | "com")
}

/// 从可执行文件名推断解释器 ID。
pub fn infer_interpreter_id_from_exe_path(exe_path: &str) -> String {
    let fname = Path::new(exe_path)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if fname == "pwsh.exe" {
        "pwsh".to_string()
    } else if fname == "powershell.exe" {
        "powershell".to_string()
    } else if fname == "node.exe" {
        "node".to_string()
    } else if fname == "python.exe"
        || fname == "python3.exe"
        || fname == "py.exe"
        || fname.starts_with("python3")
    {
        "python".to_string()
    } else if fname.starts_with("autohotkey") {
        "ahk".to_string()
    } else {
        "custom".to_string()
    }
}

/// JSON -> `ExternalScriptSpec`（兼容 `interpreterPath` / `externalInterpreterPath` 双向别名）。
pub fn external_script_spec_from_json(val: &Value) -> ExternalScriptSpec {
    let Some(obj) = val.as_object() else {
        return ExternalScriptSpec::default();
    };
    let interpreter = normalize_external_interpreter(
        obj.get("interpreter")
            .and_then(Value::as_str)
            .unwrap_or("auto"),
    );
    let mut interpreter_path = obj
        .get("interpreterPath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut external_interpreter_path = obj
        .get("externalInterpreterPath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if external_interpreter_path.is_empty() && !interpreter_path.is_empty() {
        external_interpreter_path = interpreter_path.clone();
    } else if interpreter_path.is_empty() && !external_interpreter_path.is_empty() {
        interpreter_path = external_interpreter_path.clone();
    }
    let script_path = obj
        .get("scriptPath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let script_code = obj
        .get("scriptCode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let args = obj
        .get("args")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let timeout_ms = clamp_external_script_timeout_ms(
        obj.get("timeoutMs")
            .and_then(Value::as_u64)
            .unwrap_or(u64::from(EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS)) as u32,
    );
    ExternalScriptSpec {
        interpreter,
        interpreter_path,
        script_path,
        script_code,
        args,
        timeout_ms,
        external_interpreter_path,
    }
}

/// `ExternalScriptSpec` -> JSON。
pub fn external_script_spec_to_json(spec: &ExternalScriptSpec) -> Value {
    let eff = effective_external_interpreter_path(spec);
    json!({
        "interpreter": normalize_external_interpreter(&spec.interpreter),
        "interpreterPath": eff,
        "externalInterpreterPath": eff,
        "scriptPath": spec.script_path,
        "scriptCode": spec.script_code,
        "args": spec.args,
        "timeoutMs": clamp_external_script_timeout_ms(spec.timeout_ms),
    })
}

/// 完整安全校验：检查路径安全格式且对应本地常规可执行文件存在（排除 WindowsApps 0 字节 stub）。
pub fn is_safe_local_executable_path(utf8_path: &str) -> bool {
    let trimmed = utf8_path.trim();
    if trimmed.is_empty() || has_unsafe_interpreter_path_chars(trimmed) {
        return false;
    }
    let expanded = unquote_str(&expand_env_str(trimmed));
    if !is_safe_executable_path_syntax(&expanded) {
        return false;
    }
    is_regular_file(&expanded) && !is_windows_apps_alias_stub(&expanded)
}

/// 探测用户本机已安装的脚本解释器 (`pwsh` / `powershell` / `node` / `python` / `ahk`)。
pub fn detect_installed_interpreters() -> Vec<DetectedInterpreter> {
    let mut out = Vec::with_capacity(5);
    let mut push = |id: &str, label: &str, found: Option<String>| {
        let available = found.as_deref().is_some_and(|s| !s.is_empty());
        out.push(DetectedInterpreter {
            id: id.to_string(),
            label: label.to_string(),
            path: found.unwrap_or_default(),
            available,
        });
    };

    // 1. PowerShell 7 (pwsh)
    let pwsh = search_exe_on_path("pwsh.exe", false).or_else(|| {
        find_first_existing_candidate(
            &[
                r"%ProgramFiles%\PowerShell\7\pwsh.exe",
                r"%ProgramFiles%\PowerShell\7-preview\pwsh.exe",
                r"%LocalAppData%\Microsoft\PowerShell\7\pwsh.exe",
            ],
            false,
        )
    });
    push("pwsh", "PowerShell 7", pwsh);

    // 2. Windows PowerShell 5.1
    let ps = search_exe_on_path("powershell.exe", false).or_else(|| {
        find_first_existing_candidate(
            &[r"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"],
            false,
        )
    });
    push("powershell", "Windows PowerShell", ps);

    // 3. Node.js
    let node = search_exe_on_path("node.exe", false).or_else(|| {
        find_first_existing_candidate(
            &[
                r"%ProgramFiles%\nodejs\node.exe",
                r"%LocalAppData%\Programs\nodejs\node.exe",
            ],
            false,
        )
    });
    push("node", "Node.js", node);

    // 4. Python（严格跳过 WindowsApps 0 字节应用商店别名 stub）
    let py = search_exe_on_path("python.exe", true)
        .or_else(|| search_exe_on_path("python3.exe", true))
        .or_else(find_python_in_standard_dirs);
    push("python", "Python", py);

    // 5. AutoHotkey (v2 优先，兼容 v1)
    let ahk = search_exe_on_path("AutoHotkey64.exe", false)
        .or_else(|| search_exe_on_path("AutoHotkey.exe", false))
        .or_else(|| {
            find_first_existing_candidate(
                &[
                    r"%ProgramFiles%\AutoHotkey\v2\AutoHotkey64.exe",
                    r"%ProgramFiles%\AutoHotkey\AutoHotkey64.exe",
                    r"%ProgramFiles%\AutoHotkey\AutoHotkey.exe",
                    r"%ProgramFiles%\AutoHotkey\AutoHotkeyU64.exe",
                    r"%LocalAppData%\Programs\AutoHotkey\v2\AutoHotkey64.exe",
                ],
                false,
            )
        });
    push("ahk", "AutoHotkey", ahk);

    out
}

/// 根据规范与脚本扩展名解析最终使用的解释器 ID 与本地绝对路径。
pub fn resolve_external_interpreter(
    spec: &ExternalScriptSpec,
) -> Result<(String, String), String> {
    let requested = normalize_external_interpreter(&spec.interpreter);
    let eff_path = effective_external_interpreter_path(spec);

    if !eff_path.is_empty() {
        if has_unsafe_interpreter_path_chars(&eff_path) {
            return Err("invalid_interpreter_path".to_string());
        }
        let expanded = unquote_str(&expand_env_str(&eff_path));
        if !is_safe_executable_path_syntax(&expanded) {
            return Err("invalid_interpreter_path".to_string());
        }
        if is_regular_file(&expanded) && !is_windows_apps_alias_stub(&expanded) {
            let id = if requested == "auto" {
                infer_interpreter_id_from_exe_path(&expanded)
            } else {
                requested
            };
            return Ok((id, expanded));
        }
        return Err(format!("interpreter_not_found:{requested}"));
    }

    if requested == "custom" {
        return Err("interpreter_not_found:custom".to_string());
    }

    let detected = detect_installed_interpreters();
    let find_by_id = |id: &str| -> Option<String> {
        detected
            .iter()
            .find(|d| d.id == id && d.available && !d.path.is_empty())
            .map(|d| d.path.clone())
    };

    if requested != "auto" {
        if let Some(p) = find_by_id(&requested) {
            return Ok((requested, p));
        }
        return Err(format!("interpreter_not_found:{requested}"));
    }

    if !spec.script_path.trim().is_empty() {
        let ext = Path::new(spec.script_path.trim())
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| format!(".{}", s.to_ascii_lowercase()))
            .unwrap_or_default();
        match ext.as_str() {
            ".ps1" => {
                if let Some(p) = find_by_id("pwsh") {
                    return Ok(("pwsh".to_string(), p));
                }
                if let Some(p) = find_by_id("powershell") {
                    return Ok(("powershell".to_string(), p));
                }
            }
            ".js" | ".mjs" | ".cjs" => {
                if let Some(p) = find_by_id("node") {
                    return Ok(("node".to_string(), p));
                }
            }
            ".py" => {
                if let Some(p) = find_by_id("python") {
                    return Ok(("python".to_string(), p));
                }
            }
            ".ahk" | ".ah2" => {
                if let Some(p) = find_by_id("ahk") {
                    return Ok(("ahk".to_string(), p));
                }
            }
            _ => {}
        }
    }

    for id in ["pwsh", "powershell", "node", "python", "ahk"] {
        if let Some(p) = find_by_id(id) {
            return Ok((id.to_string(), p));
        }
    }
    Err("interpreter_not_found:auto".to_string())
}

/// 使用独立 UTF-8 匿名管道与 Job Object 超时保护静默运行外部脚本。
pub fn run_external_script_with_pipe(
    spec: &ExternalScriptSpec,
    stdin_utf8: &str,
    env_vars: &HashMap<String, String>,
) -> ExternalScriptRunResult {
    #[cfg(windows)]
    {
        win_runner::run_external_script_with_pipe_win32(spec, stdin_utf8, env_vars)
    }
    #[cfg(not(windows))]
    {
        let _ = (spec, stdin_utf8, env_vars);
        ExternalScriptRunResult {
            success: false,
            error: "unsupported_platform".to_string(),
            ..Default::default()
        }
    }
}

fn unquote_str(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn is_regular_file(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_file()
}

fn expand_env_str(raw: &str) -> String {
    #[cfg(windows)]
    {
        win_runner::expand_env_w(raw)
    }
    #[cfg(not(windows))]
    {
        raw.to_string()
    }
}

/// 识别 WindowsApps 下的 Microsoft Store 0 字节应用执行别名 stub。
pub fn is_windows_apps_alias_stub(path: &str) -> bool {
    #[cfg(windows)]
    {
        win_runner::is_windows_apps_alias_stub_win32(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

fn search_exe_on_path(exe_name: &str, skip_windows_apps_stub: bool) -> Option<String> {
    #[cfg(windows)]
    {
        win_runner::search_exe_on_path_win32(exe_name, skip_windows_apps_stub)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe_name, skip_windows_apps_stub);
        None
    }
}

fn find_first_existing_candidate(
    candidates: &[&str],
    skip_windows_apps_stub: bool,
) -> Option<String> {
    for &raw in candidates {
        let expanded = expand_env_str(raw);
        if is_regular_file(&expanded) {
            if skip_windows_apps_stub && is_windows_apps_alias_stub(&expanded) {
                continue;
            }
            return Some(expanded);
        }
    }
    None
}

fn find_python_in_standard_dirs() -> Option<String> {
    let local_py = expand_env_str(r"%LocalAppData%\Programs\Python");
    let base_dirs = [
        local_py.as_str(),
        r"C:\Python313",
        r"C:\Python312",
        r"C:\Python311",
        r"C:\Python310",
    ];
    let mut found = Vec::new();
    for dir in base_dirs {
        let dpath = Path::new(dir);
        if !dpath.exists() {
            continue;
        }
        let direct = dpath.join("python.exe");
        if direct.is_file() {
            found.push(direct.to_string_lossy().into_owned());
            continue;
        }
        if let Ok(rd) = std::fs::read_dir(dpath) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let py = p.join("python.exe");
                    if py.is_file() {
                        found.push(py.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().next()
}

fn strip_single_trailing_newline(mut s: String) -> String {
    if s.ends_with('\n') {
        s.pop();
        if s.ends_with('\r') {
            s.pop();
        }
    }
    s
}

fn truncate_utf8_head(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s[..cut].to_string()
}

fn temp_extension_for_interpreter(interp_id: &str) -> &'static str {
    match interp_id {
        "pwsh" | "powershell" => ".ps1",
        "node" => ".js",
        "python" => ".py",
        "ahk" => ".ahk",
        _ => ".txt",
    }
}

fn escape_powershell_single_quoted(s: &str) -> String {
    s.replace('\'', "''")
}

struct ScopedTempFile {
    path: Option<PathBuf>,
}

impl ScopedTempFile {
    fn none() -> Self {
        Self { path: None }
    }

    fn set(&mut self, p: PathBuf) {
        self.path = Some(p);
    }

    fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

impl Drop for ScopedTempFile {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn make_unique_script_temp_path(prefix: &str, ext: &str) -> PathBuf {
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("{prefix}_{pid}_{nanos}_{seq}{ext}"))
}

#[cfg(windows)]
mod win_runner {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use super::*;

    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const STARTF_USESHOWWINDOW: u32 = 0x0000_0001;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const SW_HIDE: u16 = 0;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Win32FileAttributeData {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        file_size_high: u32,
        file_size_low: u32,
    }

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        security_descriptor: *mut c_void,
        inherit_handle: i32,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: u32,
        y: u32,
        x_size: u32,
        y_size: u32,
        x_count_chars: u32,
        y_count_chars: u32,
        fill_attribute: u32,
        flags: u32,
        show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        std_input: *mut c_void,
        std_output: *mut c_void,
        std_error: *mut c_void,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ProcessInformation {
        process: *mut c_void,
        thread: *mut c_void,
        process_id: u32,
        thread_id: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ExpandEnvironmentStringsW(src: *const u16, dst: *mut u16, size: u32) -> u32;
        fn GetFileAttributesExW(
            file_name: *const u16,
            info_level_id: i32,
            file_information: *mut c_void,
        ) -> i32;
        fn SearchPathW(
            path: *const u16,
            file_name: *const u16,
            extension: *const u16,
            buffer_length: u32,
            buffer: *mut u16,
            file_part: *mut *mut u16,
        ) -> u32;
        fn GetEnvironmentStringsW() -> *mut u16;
        fn FreeEnvironmentStringsW(penv: *mut u16) -> i32;
        fn CreatePipe(
            read_pipe: *mut *mut c_void,
            write_pipe: *mut *mut c_void,
            pipe_attributes: *const SecurityAttributes,
            size: u32,
        ) -> i32;
        fn SetHandleInformation(object: *mut c_void, mask: u32, flags: u32) -> i32;
        fn CreateJobObjectW(
            job_attributes: *const c_void,
            name: *const u16,
        ) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            info_class: i32,
            info: *const c_void,
            info_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
        fn CreateProcessW(
            application_name: *const u16,
            command_line: *mut u16,
            process_attributes: *const c_void,
            thread_attributes: *const c_void,
            inherit_handles: i32,
            creation_flags: u32,
            environment: *const c_void,
            current_directory: *const u16,
            startup_info: *const StartupInfoW,
            process_information: *mut ProcessInformation,
        ) -> i32;
        fn ResumeThread(thread: *mut c_void) -> u32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
        fn GetExitCodeProcess(process: *mut c_void, exit_code: *mut u32) -> i32;
        fn ReadFile(
            file: *mut c_void,
            buffer: *mut u8,
            bytes_to_read: u32,
            bytes_read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn WriteFile(
            file: *mut c_void,
            buffer: *const u8,
            bytes_to_write: u32,
            bytes_written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CreateProcessAsUserW(
            token: *mut c_void,
            application_name: *const u16,
            command_line: *mut u16,
            process_attributes: *const c_void,
            thread_attributes: *const c_void,
            inherit_handles: i32,
            creation_flags: u32,
            environment: *const c_void,
            current_directory: *const u16,
            startup_info: *const StartupInfoW,
            process_information: *mut ProcessInformation,
        ) -> i32;
    }

    struct ScopedHandle(*mut c_void);

    unsafe impl Send for ScopedHandle {}

    impl ScopedHandle {
        fn new(h: *mut c_void) -> Self {
            Self(h)
        }

        fn is_valid(&self) -> bool {
            !self.0.is_null() && self.0 != (-1isize as *mut c_void)
        }

        fn raw(&self) -> *mut c_void {
            self.0
        }

        fn close(&mut self) {
            if self.is_valid() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
            self.0 = null_mut();
        }
    }

    impl Drop for ScopedHandle {
        fn drop(&mut self) {
            self.close();
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn expand_env_w(raw: &str) -> String {
        if raw.is_empty() {
            return String::new();
        }
        let w = to_wide_null(raw);
        let needed = unsafe { ExpandEnvironmentStringsW(w.as_ptr(), null_mut(), 0) };
        if needed == 0 || needed > 32_768 {
            return raw.to_string();
        }
        let mut buf = vec![0u16; needed as usize];
        let written = unsafe { ExpandEnvironmentStringsW(w.as_ptr(), buf.as_mut_ptr(), needed) };
        if written == 0 || written > needed {
            return raw.to_string();
        }
        let len = (written as usize).saturating_sub(1);
        String::from_utf16_lossy(&buf[..len])
    }

    pub(super) fn is_windows_apps_alias_stub_win32(path: &str) -> bool {
        let lower = path.to_ascii_lowercase();
        if !lower.contains("\\microsoft\\windowsapps\\") {
            return false;
        }
        let w = to_wide_null(path);
        let mut data = Win32FileAttributeData::default();
        let ok = unsafe {
            GetFileAttributesExW(w.as_ptr(), 0, (&mut data as *mut Win32FileAttributeData).cast())
        };
        if ok == 0 {
            return true;
        }
        let is_reparse = (data.file_attributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
        let is_zero = data.file_size_high == 0 && data.file_size_low == 0;
        let is_dir = (data.file_attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        !is_dir && is_reparse && is_zero
    }

    pub(super) fn search_exe_on_path_win32(
        exe_name: &str,
        skip_windows_apps_stub: bool,
    ) -> Option<String> {
        if exe_name.is_empty() {
            return None;
        }
        let w = to_wide_null(exe_name);
        let needed = unsafe { SearchPathW(null_mut(), w.as_ptr(), null_mut(), 0, null_mut(), null_mut()) };
        if needed == 0 || needed > 32_768 {
            return None;
        }
        let mut buf = vec![0u16; needed as usize];
        let mut file_part = null_mut();
        let len = unsafe {
            SearchPathW(
                null_mut(),
                w.as_ptr(),
                null_mut(),
                needed,
                buf.as_mut_ptr(),
                &mut file_part,
            )
        };
        if len == 0 || len >= needed {
            return None;
        }
        let found = String::from_utf16_lossy(&buf[..len as usize]);
        if skip_windows_apps_stub && is_windows_apps_alias_stub_win32(&found) {
            return None;
        }
        Some(found)
    }

    fn build_merged_environment_block(extra: &HashMap<String, String>) -> Vec<u16> {
        let mut merged: BTreeMap<String, (String, String)> = BTreeMap::new();
        let raw_block = unsafe { GetEnvironmentStringsW() };
        if !raw_block.is_null() {
            let mut p = raw_block;
            unsafe {
                while *p != 0 {
                    let mut len = 0usize;
                    while *p.add(len) != 0 {
                        len += 1;
                    }
                    let entry = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                    p = p.add(len + 1);
                    if let Some(eq) = entry.find('=')
                        && eq > 0
                    {
                        let k = entry[..eq].to_string();
                        let v = entry[eq + 1..].to_string();
                        merged.insert(k.to_ascii_lowercase(), (k, v));
                    }
                }
                let _ = FreeEnvironmentStringsW(raw_block);
            }
        }
        for (k, v) in extra {
            if !k.is_empty() {
                merged.insert(k.to_ascii_lowercase(), (k.clone(), v.clone()));
            }
        }
        let mut block = Vec::with_capacity(4096);
        for (_, (k, v)) in merged {
            block.extend(k.encode_utf16());
            block.push(b'=' as u16);
            block.extend(v.encode_utf16());
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        block
    }

    fn read_pipe_to_vec(raw_handle: usize, max_bytes: usize) -> Vec<u8> {
        let h = raw_handle as *mut c_void;
        let mut out = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut bytes_read = 0u32;
        while unsafe {
            ReadFile(
                h,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut bytes_read,
                null_mut(),
            )
        } != 0
            && bytes_read > 0
        {
            if out.len() < max_bytes {
                let remain = max_bytes - out.len();
                let take = remain.min(bytes_read as usize);
                out.extend_from_slice(&chunk[..take]);
            }
        }
        out
    }

    pub(super) fn run_external_script_with_pipe_win32(
        spec: &ExternalScriptSpec,
        stdin_utf8: &str,
        env_vars: &HashMap<String, String>,
    ) -> ExternalScriptRunResult {
        let started = Instant::now();
        let mut res = ExternalScriptRunResult::default();
        let finish = |r: &mut ExternalScriptRunResult| {
            r.elapsed_ms = started.elapsed().as_millis() as u64;
        };

        let has_inline = !spec.script_code.trim().is_empty();
        let trimmed_script_path = spec.script_path.trim();
        if !has_inline && trimmed_script_path.is_empty() {
            res.error = "external_script_empty".to_string();
            finish(&mut res);
            return res;
        }

        let (interp_id, exe_path) = match resolve_external_interpreter(spec) {
            Ok(pair) => pair,
            Err(err) => {
                res.error = err;
                finish(&mut res);
                return res;
            }
        };
        res.interpreter_used = interp_id.clone();

        let mut temp_script_guard = ScopedTempFile::none();
        let mut temp_in_guard = ScopedTempFile::none();
        let mut temp_out_guard = ScopedTempFile::none();

        let target_script_path = if has_inline {
            let ext = temp_extension_for_interpreter(&interp_id);
            let p = make_unique_script_temp_path("t3k_wf_script", ext);
            let mut payload = Vec::with_capacity(spec.script_code.len() + 3);
            if interp_id == "powershell" {
                payload.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            payload.extend_from_slice(spec.script_code.as_bytes());
            if std::fs::write(&p, &payload).is_err() {
                res.error = "temp_script_write_failed".to_string();
                finish(&mut res);
                return res;
            }
            let s = p.to_string_lossy().into_owned();
            temp_script_guard.set(p);
            s
        } else {
            let p = unquote_str(&expand_env_w(trimmed_script_path));
            if !is_regular_file(&p) {
                res.error = "script_file_not_found".to_string();
                finish(&mut res);
                return res;
            }
            p
        };

        let in_path = make_unique_script_temp_path("t3k_wf_in", ".txt");
        let out_path = make_unique_script_temp_path("t3k_wf_out", ".txt");
        let _ = std::fs::write(&in_path, stdin_utf8.as_bytes());
        temp_in_guard.set(in_path.clone());
        temp_out_guard.set(out_path.clone());

        let mut merged_env = env_vars.clone();
        merged_env.insert("PYTHONIOENCODING".to_string(), "utf-8".to_string());
        merged_env.insert("PYTHONUTF8".to_string(), "1".to_string());
        merged_env.insert(
            "TOOLS3000_INPUT_FILE".to_string(),
            in_path.to_string_lossy().into_owned(),
        );
        merged_env.insert(
            "TOOLS3000_OUTPUT_FILE".to_string(),
            out_path.to_string_lossy().into_owned(),
        );
        let env_block = build_merged_environment_block(&merged_env);

        let extra_args = spec.args.trim();
        let cmd_line = match interp_id.as_str() {
            "pwsh" => {
                let mut s = format!(
                    "\"{exe_path}\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{target_script_path}\""
                );
                if !extra_args.is_empty() {
                    s.push(' ');
                    s.push_str(extra_args);
                }
                s
            }
            "powershell" => {
                let esc = escape_powershell_single_quoted(&target_script_path);
                let mut ps_cmd = format!(
                    "$u=[System.Text.UTF8Encoding]::new($false);[Console]::InputEncoding=$u;[Console]::OutputEncoding=$u;$OutputEncoding=$u;& '{esc}'"
                );
                if !extra_args.is_empty() {
                    ps_cmd.push(' ');
                    ps_cmd.push_str(extra_args);
                }
                ps_cmd.push_str(
                    "; if ($null -ne $LASTEXITCODE -and $LASTEXITCODE -ne 0) { exit $LASTEXITCODE } elseif (-not $?) { exit 1 }",
                );
                format!(
                    "\"{exe_path}\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"{ps_cmd}\""
                )
            }
            "python" => {
                let mut s = format!("\"{exe_path}\" -X utf8 \"{target_script_path}\"");
                if !extra_args.is_empty() {
                    s.push(' ');
                    s.push_str(extra_args);
                }
                s
            }
            "ahk" => {
                let mut s = format!("\"{exe_path}\" /ErrorStdOut \"{target_script_path}\"");
                if !extra_args.is_empty() {
                    s.push(' ');
                    s.push_str(extra_args);
                }
                s
            }
            _ => {
                let mut s = format!("\"{exe_path}\" \"{target_script_path}\"");
                if !extra_args.is_empty() {
                    s.push(' ');
                    s.push_str(extra_args);
                }
                s
            }
        };

        let sa = SecurityAttributes {
            length: std::mem::size_of::<SecurityAttributes>() as u32,
            security_descriptor: null_mut(),
            inherit_handle: 1,
        };
        let (mut raw_in_r, mut raw_in_w) = (null_mut(), null_mut());
        let (mut raw_out_r, mut raw_out_w) = (null_mut(), null_mut());
        let (mut raw_err_r, mut raw_err_w) = (null_mut(), null_mut());

        let pipes_ok = unsafe {
            CreatePipe(&mut raw_in_r, &mut raw_in_w, &sa, 0) != 0
                && CreatePipe(&mut raw_out_r, &mut raw_out_w, &sa, 0) != 0
                && CreatePipe(&mut raw_err_r, &mut raw_err_w, &sa, 0) != 0
        };
        let mut h_in_r = ScopedHandle::new(raw_in_r);
        let mut h_in_w = ScopedHandle::new(raw_in_w);
        let h_out_r = ScopedHandle::new(raw_out_r);
        let mut h_out_w = ScopedHandle::new(raw_out_w);
        let h_err_r = ScopedHandle::new(raw_err_r);
        let mut h_err_w = ScopedHandle::new(raw_err_w);

        if !pipes_ok {
            res.error = "pipe_create_failed".to_string();
            finish(&mut res);
            return res;
        }

        unsafe {
            let _ = SetHandleInformation(h_in_w.raw(), HANDLE_FLAG_INHERIT, 0);
            let _ = SetHandleInformation(h_out_r.raw(), HANDLE_FLAG_INHERIT, 0);
            let _ = SetHandleInformation(h_err_r.raw(), HANDLE_FLAG_INHERIT, 0);
        }

        let mut h_job = ScopedHandle::new(unsafe { CreateJobObjectW(null_mut(), null_mut()) });
        if h_job.is_valid() {
            let mut jeli = JobObjectExtendedLimitInformation::default();
            jeli.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            unsafe {
                let _ = SetInformationJobObject(
                    h_job.raw(),
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&jeli as *const JobObjectExtendedLimitInformation).cast(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                );
            }
        }

        let si = StartupInfoW {
            cb: std::mem::size_of::<StartupInfoW>() as u32,
            reserved: null_mut(),
            desktop: null_mut(),
            title: null_mut(),
            x: 0,
            y: 0,
            x_size: 0,
            y_size: 0,
            x_count_chars: 0,
            y_count_chars: 0,
            fill_attribute: 0,
            flags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
            show_window: SW_HIDE,
            cb_reserved2: 0,
            lp_reserved2: null_mut(),
            std_input: h_in_r.raw(),
            std_output: h_out_w.raw(),
            std_error: h_err_w.raw(),
        };
        let mut pi = ProcessInformation::default();
        let exe_w = to_wide_null(&exe_path);
        let mut cmd_w = to_wide_null(&cmd_line);
        let cmd_ptr = cmd_w.as_mut_ptr();
        let pi_ptr = &mut pi as *mut ProcessInformation;
        let flags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED;
        let elevated = t3k_isolation::privilege::is_current_process_elevated();
        let spawn_result = spawn_external_process_with_demotion(
            elevated,
            t3k_isolation::build_medium_il_demoted_token,
            |token| unsafe {
                CreateProcessAsUserW(
                    token.raw_handle().0,
                    exe_w.as_ptr(),
                    cmd_ptr,
                    null_mut(),
                    null_mut(),
                    1,
                    flags,
                    env_block.as_ptr().cast(),
                    null_mut(),
                    &si,
                    pi_ptr,
                )
            },
            || unsafe {
                CreateProcessW(
                    exe_w.as_ptr(),
                    cmd_ptr,
                    null_mut(),
                    null_mut(),
                    1,
                    flags,
                    env_block.as_ptr().cast(),
                    null_mut(),
                    &si,
                    pi_ptr,
                )
            },
            || unsafe { GetLastError() },
        );

        // 立刻关闭父进程侧子进程端管道句柄防 EOF 死锁
        h_in_r.close();
        h_out_w.close();
        h_err_w.close();

        if let Err(err_msg) = spawn_result {
            h_in_w.close();
            res.error = err_msg;
            finish(&mut res);
            return res;
        }

        let h_proc = ScopedHandle::new(pi.process);
        let h_thread = ScopedHandle::new(pi.thread);

        if h_job.is_valid() {
            unsafe {
                let _ = AssignProcessToJobObject(h_job.raw(), h_proc.raw());
            }
        }
        unsafe {
            let _ = ResumeThread(h_thread.raw());
        }

        let cancel_write = std::sync::Arc::new(AtomicBool::new(false));
        let cancel_for_in = std::sync::Arc::clone(&cancel_write);
        let stdin_bytes = stdin_utf8.as_bytes().to_vec();
        let out_raw_usize = h_out_r.raw() as usize;
        let err_raw_usize = h_err_r.raw() as usize;

        let out_thread = std::thread::spawn(move || {
            read_pipe_to_vec(out_raw_usize, EXTERNAL_SCRIPT_MAX_PIPE_BYTES)
        });
        let err_thread = std::thread::spawn(move || {
            read_pipe_to_vec(err_raw_usize, EXTERNAL_SCRIPT_MAX_PIPE_BYTES)
        });
        let in_thread = std::thread::spawn(move || {
            let mut writer = h_in_w;
            let mut offset = 0usize;
            while offset < stdin_bytes.len() && !cancel_for_in.load(Ordering::Acquire) {
                let chunk_len = (stdin_bytes.len() - offset).min(4096) as u32;
                let mut written = 0u32;
                let ok = unsafe {
                    WriteFile(
                        writer.raw(),
                        stdin_bytes.as_ptr().add(offset),
                        chunk_len,
                        &mut written,
                        null_mut(),
                    )
                };
                if ok == 0 || written == 0 {
                    break;
                }
                offset += written as usize;
            }
            writer.close();
        });

        let timeout_ms = clamp_external_script_timeout_ms(spec.timeout_ms);
        let wait_res = unsafe { WaitForSingleObject(h_proc.raw(), timeout_ms) };
        if wait_res == WAIT_TIMEOUT {
            res.timed_out = true;
            cancel_write.store(true, Ordering::Release);
            if h_job.is_valid() {
                unsafe {
                    let _ = TerminateJobObject(h_job.raw(), 1);
                }
            }
            unsafe {
                let _ = TerminateProcess(h_proc.raw(), 1);
                let _ = WaitForSingleObject(h_proc.raw(), 1_500);
            }
        } else {
            let mut code = 0u32;
            if unsafe { GetExitCodeProcess(h_proc.raw(), &mut code) } != 0 {
                res.exit_code = code;
            }
        }

        // 关闭 Job 句柄释放残留孙进程，保证读写线程尽快收到管道 EOF
        h_job.close();
        drop(h_thread);
        drop(h_proc);

        let _ = in_thread.join();
        let stdout_raw = out_thread.join().unwrap_or_default();
        let stderr_raw = err_thread.join().unwrap_or_default();

        res.stdout_utf8 =
            strip_single_trailing_newline(String::from_utf8_lossy(&stdout_raw).into_owned());
        res.stderr_utf8 =
            strip_single_trailing_newline(String::from_utf8_lossy(&stderr_raw).into_owned());

        if res.timed_out {
            res.success = false;
            res.error = "external_script_timeout".to_string();
            finish(&mut res);
            return res;
        }

        if res.exit_code != 0 {
            res.success = false;
            let snippet = res.stderr_utf8.trim();
            if !snippet.is_empty() {
                res.error = format!(
                    "external_script_failed: {}",
                    truncate_utf8_head(snippet, 240)
                );
            } else {
                res.error = format!("external_script_exit_{}", res.exit_code);
            }
            finish(&mut res);
            return res;
        }

        if res.stdout_utf8.is_empty()
            && let Some(out_p) = temp_out_guard.path()
            && let Ok(mut file_bytes) = std::fs::read(out_p)
            && !file_bytes.is_empty()
        {
            if file_bytes.len() > EXTERNAL_SCRIPT_MAX_PIPE_BYTES {
                file_bytes.truncate(EXTERNAL_SCRIPT_MAX_PIPE_BYTES);
            }
            res.stdout_utf8 =
                strip_single_trailing_newline(String::from_utf8_lossy(&file_bytes).into_owned());
        }

        let _ = (&temp_script_guard, &temp_in_guard, &temp_out_guard);
        res.success = true;
        finish(&mut res);
        res
    }

    fn spawn_external_process_with_demotion<T, FBuild, FAsUser, FDirect, FErr>(
        elevated: bool,
        build_demoted_token: FBuild,
        mut spawn_as_user: FAsUser,
        mut spawn_direct: FDirect,
        get_last_error: FErr,
    ) -> Result<(), String>
    where
        FBuild: FnOnce() -> Result<T, String>,
        FAsUser: FnMut(&T) -> i32,
        FDirect: FnMut() -> i32,
        FErr: Fn() -> u32,
    {
        if elevated {
            // High-IL 下强制降权：令牌构造失败或 CreateProcessAsUserW 失败一律 Fail-Closed，严禁回退 CreateProcessW
            let token = match build_demoted_token() {
                Ok(tok) => tok,
                Err(reason) => {
                    t3k_logging::t3k_warn!(
                        "[WARN] High-IL 外部脚本降权令牌构造失败，拒绝派生子进程 (Fail-Closed): {}",
                        reason
                    );
                    return Err("demoted_process_spawn_failed".to_string());
                }
            };
            if spawn_as_user(&token) == 0 {
                let win32_err = get_last_error();
                t3k_logging::t3k_warn!(
                    "[WARN] High-IL CreateProcessAsUserW(Medium-IL) 启动外部脚本失败，拒绝回退 CreateProcessW (win32_error={})",
                    win32_err
                );
                return Err("demoted_process_spawn_failed".to_string());
            }
            return Ok(());
        }

        if spawn_direct() == 0 {
            let err = get_last_error();
            return Err(format!("create_process_failed:{err}"));
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn high_il_token_build_failure_fails_closed_without_fallback() {
            let mut direct_called = false;
            let mut as_user_called = false;
            let res = spawn_external_process_with_demotion::<(), _, _, _, _>(
                true,
                || Err("simulated_token_error".to_string()),
                |_| {
                    as_user_called = true;
                    1
                },
                || {
                    direct_called = true;
                    1
                },
                || 5,
            );
            assert_eq!(res, Err("demoted_process_spawn_failed".to_string()));
            assert!(!as_user_called);
            assert!(!direct_called, "High-IL 降权失败绝不允许回退 CreateProcessW");
        }

        #[test]
        fn high_il_create_process_as_user_failure_fails_closed_without_fallback() {
            let mut direct_called = false;
            let mut as_user_called = false;
            let res = spawn_external_process_with_demotion(
                true,
                || Ok(()),
                |_| {
                    as_user_called = true;
                    0
                },
                || {
                    direct_called = true;
                    1
                },
                || 1314,
            );
            assert_eq!(res, Err("demoted_process_spawn_failed".to_string()));
            assert!(as_user_called);
            assert!(
                !direct_called,
                "CreateProcessAsUserW 失败绝不允许回退 CreateProcessW"
            );
        }

        #[test]
        fn medium_il_uses_direct_create_process_without_demotion() {
            let mut direct_called = false;
            let mut as_user_called = false;
            let res = spawn_external_process_with_demotion::<(), _, _, _, _>(
                false,
                || unreachable!("Medium-IL 不应构造降权令牌"),
                |_| {
                    as_user_called = true;
                    1
                },
                || {
                    direct_called = true;
                    1
                },
                || 0,
            );
            assert_eq!(res, Ok(()));
            assert!(!as_user_called);
            assert!(direct_called);
        }

        #[test]
        fn external_script_runner_executes_powershell_echo_cleanly() {
            let detected = detect_installed_interpreters();
            if !detected
                .iter()
                .any(|d| d.id == "powershell" && d.available)
            {
                return;
            }
            let spec = ExternalScriptSpec {
                interpreter: "powershell".to_string(),
                script_code: "Write-Output 't3k_runner_ok'".to_string(),
                timeout_ms: 5_000,
                ..Default::default()
            };
            let res = run_external_script_with_pipe(&spec, "", &HashMap::new());
            assert!(res.success, "unexpected script failure: {:?}", res);
            assert_eq!(res.stdout_utf8.trim(), "t3k_runner_ok");
        }
    }
}
