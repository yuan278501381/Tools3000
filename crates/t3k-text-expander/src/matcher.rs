//! 前缀/边界触发词匹配引擎 `TextExpanderMatcher` 与单遍动态模板/光标定位 (`$|` / `{{cursor}}`) 展开引擎。

use std::sync::Arc;

use regex::{Regex, RegexBuilder};

use crate::constants::{
    DEFAULT_MAX_CLIPBOARD_CHARS, FAST_DIRECT_UNICODE_MAX_CHARS, MAX_BUFFER_LEN, MAX_MACRO_TOKEN_LEN,
    MAX_REGEX_PATTERN_LEN,
};
use crate::types::{
    ContentMode, MatchMode, TextExpanderRule, TextExpanderSettings, TriggerMode,
    is_globally_vetoed_process, rule_applies_to_process,
};

/// 平台无关本地日期时间快照（便于单元测试注入确定性时间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// `0=周日..6=周六`；若 `< 0` 则按公历年月日自动推导。
    pub weekday: i32,
    /// 若 `== 0` 则按年月日时分秒推导等效秒数。
    pub unix_seconds: i64,
}

impl Default for LocalDateTime {
    fn default() -> Self {
        Self {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            weekday: -1,
            unix_seconds: 0,
        }
    }
}

/// 模板展开上下文。
pub struct TemplateExpansionContext<'a> {
    pub now: LocalDateTime,
    pub clipboard_text: &'a str,
    pub user_name: &'a str,
    pub locale_code: &'a str,
    pub max_clipboard_chars: usize,
    pub matched_text: &'a str,
    pub captures: &'a [String],
    pub uuid_generator: Option<&'a dyn Fn() -> String>,
}

impl Default for TemplateExpansionContext<'_> {
    fn default() -> Self {
        Self {
            now: LocalDateTime::default(),
            clipboard_text: "",
            user_name: "user",
            locale_code: "en",
            max_clipboard_chars: DEFAULT_MAX_CLIPBOARD_CHARS,
            matched_text: "",
            captures: &[],
            uuid_generator: None,
        }
    }
}

/// 模板动态展开结果（含 `$|` / `{{cursor}}` 光标左移步数）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExpandedOutput {
    pub text: String,
    pub move_left_steps: usize,
}

/// 规则触发命中结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchResult {
    pub rule: TextExpanderRule,
    pub erase_count: usize,
    pub delimiter_char: Option<char>,
    pub triggered_by_delimiter: bool,
    pub matched_text: String,
    pub matched_char_count: usize,
    pub captures: Vec<String>,
}

/// 动态脚本模板求值结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptExpansionResult {
    pub success: bool,
    pub output: String,
    pub move_left_steps: usize,
    pub error: String,
}

/// 可插拔外部脚本执行器回调（依赖倒置，供 `t3k-app` 或测试替身接管 `ContentMode::ExternalScript`）。
pub type ExternalScriptRunner =
    Arc<dyn Fn(&TextExpanderRule, &str, &[String], &str) -> ScriptExpansionResult + Send + Sync>;

/// 动态模板求值器抽象（依赖倒置接口，支持内置 Lua 沙箱、外部脚本执行器或测试替身注入）。
pub trait DynamicTemplateEvaluator: Send + Sync {
    fn evaluate_lua(
        &self,
        rule: &TextExpanderRule,
        matched_text: &str,
        captures: &[String],
        clipboard_text: &str,
    ) -> ScriptExpansionResult;

    /// 求值 `ContentMode::ExternalScript` 规则（默认回退内置跨解释器管道执行器，保持所有已有实现向后兼容）。
    fn evaluate_external_script(
        &self,
        rule: &TextExpanderRule,
        matched_text: &str,
        captures: &[String],
        clipboard_text: &str,
    ) -> ScriptExpansionResult {
        run_builtin_external_script(rule, matched_text, captures, clipboard_text)
    }
}

/// 读取当前 Windows 用户名（`USERNAME` -> `USER` -> `"user"`），供 `{{user}}` 宏展开使用。
pub fn resolve_current_user_name() -> String {
    for key in ["USERNAME", "USER"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "user".to_string()
}

/// 内置外部脚本管道执行器（1:1 对齐 `main:TextExpanderManager.cpp:209-270`）：
/// 支持 `powershell` / `pwsh`（未安装 PowerShell 7 时自动平滑回退 Windows PowerShell 5.1）/
/// `python` / `node` / `ahk` / `custom`，注入 `TOOLS3000_*` 环境变量并提取 stdout 中的 `$|` 光标定位。
pub fn run_builtin_external_script(
    rule: &TextExpanderRule,
    matched_text: &str,
    captures: &[String],
    clipboard_text: &str,
) -> ScriptExpansionResult {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let code = rule.external_script.code.trim();
    if code.is_empty() {
        return ScriptExpansionResult {
            success: false,
            output: String::new(),
            move_left_steps: 0,
            error: "empty_external_script".to_string(),
        };
    }

    let lang = rule.external_script.language.trim().to_ascii_lowercase();
    let custom_interp = rule.external_script.interpreter_path.trim();
    let timeout_ms = rule.external_script.timeout_ms.clamp(500, 15_000) as u64;

    let run_once = |interp_kind: &str| -> Result<String, String> {
        let mut cmd = match interp_kind {
            "pwsh" => {
                let exe = if custom_interp.is_empty() { "pwsh.exe" } else { custom_interp };
                let mut c = Command::new(exe);
                c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", code]);
                c
            }
            "powershell" | "ps" => {
                let exe = if custom_interp.is_empty() {
                    "powershell.exe"
                } else {
                    custom_interp
                };
                let mut c = Command::new(exe);
                c.args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    code,
                ]);
                c
            }
            "python" | "py" => {
                let exe = if custom_interp.is_empty() { "python.exe" } else { custom_interp };
                let mut c = Command::new(exe);
                c.args(["-c", code]);
                c
            }
            "node" | "nodejs" | "js" | "javascript" => {
                let exe = if custom_interp.is_empty() { "node.exe" } else { custom_interp };
                let mut c = Command::new(exe);
                c.args(["-e", code]);
                c
            }
            "ahk" | "autohotkey" => {
                let exe = if custom_interp.is_empty() {
                    "AutoHotkey.exe"
                } else {
                    custom_interp
                };
                let mut c = Command::new(exe);
                c.arg("*");
                c
            }
            "cmd" | "bat" => {
                let mut c = Command::new("cmd.exe");
                c.args(["/C", code]);
                c
            }
            _ => {
                if custom_interp.is_empty() {
                    return Err(format!("unsupported_interpreter:{interp_kind}"));
                }
                let mut c = Command::new(custom_interp);
                c.arg(code);
                c
            }
        };

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("TOOLS3000_TRIGGER", matched_text)
            .env("TOOLS3000_ARG_COUNT", captures.len().to_string())
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1");

        let clip_truncated: String = clipboard_text.chars().take(16_384).collect();
        cmd.env("TOOLS3000_CLIPBOARD", clip_truncated);
        for (idx, cap) in captures.iter().take(16).enumerate() {
            cmd.env(format!("TOOLS3000_ARG{}", idx + 1), cap);
        }

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("interpreter_not_found:{interp_kind}")
            } else {
                format!("spawn_failed:{e}")
            }
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            if interp_kind == "ahk" || interp_kind == "autohotkey" {
                let _ = stdin.write_all(code.as_bytes());
            } else {
                let _ = stdin.write_all(matched_text.as_bytes());
            }
        }

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut out_bytes = Vec::new();
                    if let Some(mut out) = child.stdout.take() {
                        let _ = out.read_to_end(&mut out_bytes);
                    }
                    if !status.success() {
                        let mut err_bytes = Vec::new();
                        if let Some(mut err) = child.stderr.take() {
                            let _ = err.read_to_end(&mut err_bytes);
                        }
                        let err_msg = String::from_utf8_lossy(&err_bytes).trim().to_string();
                        return Err(if err_msg.is_empty() {
                            format!("exit_status:{}", status.code().unwrap_or(-1))
                        } else {
                            err_msg
                        });
                    }
                    let mut stdout_str = String::from_utf8_lossy(&out_bytes).into_owned();
                    while stdout_str.ends_with('\n') || stdout_str.ends_with('\r') {
                        stdout_str.pop();
                    }
                    return Ok(stdout_str);
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("external_script_timeout".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(12));
                }
                Err(e) => return Err(format!("wait_failed:{e}")),
            }
        }
    };

    let mut run_res = run_once(&lang);
    if let Err(ref err) = run_res
        && lang == "pwsh"
        && custom_interp.is_empty()
        && err == "interpreter_not_found:pwsh"
    {
        run_res = run_once("powershell");
    }

    match run_res {
        Ok(stdout_text) => {
            if stdout_text.is_empty() {
                return ScriptExpansionResult {
                    success: false,
                    output: String::new(),
                    move_left_steps: 0,
                    error: "external_script_empty_output".to_string(),
                };
            }
            let parsed = extract_cursor_placeholders(&stdout_text);
            ScriptExpansionResult {
                success: !parsed.text.is_empty(),
                output: parsed.text,
                move_left_steps: parsed.move_left_steps,
                error: String::new(),
            }
        }
        Err(err) => ScriptExpansionResult {
            success: false,
            output: String::new(),
            move_left_steps: 0,
            error: err,
        },
    }
}

/// 默认 Lua 模板求值器：
/// - 启用 `lua-scripting` feature 时对接 `t3k_lua::LuaSandboxEngine`；
/// - 未启用时（如 ARM64 交叉编译或轻量模式）仍复用 `t3k_lua::compute_fnv1a_64` 与权限常量，并优雅返回 `lua_runtime_disabled`。
#[derive(Debug, Default)]
pub struct DefaultLuaTemplateEvaluator;

impl DynamicTemplateEvaluator for DefaultLuaTemplateEvaluator {
    fn evaluate_lua(
        &self,
        rule: &TextExpanderRule,
        matched_text: &str,
        captures: &[String],
        clipboard_text: &str,
    ) -> ScriptExpansionResult {
        if rule.lua_script.trim().is_empty() {
            return ScriptExpansionResult {
                success: false,
                output: String::new(),
                move_left_steps: 0,
                error: "empty_lua_script".to_string(),
            };
        }

        // 无条件校验脚本哈希与最小权限基线（保持 t3k-lua default-features=false 强类型联动）
        let _script_hash = t3k_lua::compute_fnv1a_64(&rule.lua_script);
        let _safe_perms = t3k_lua::LuaPermission::SAFE;

        #[cfg(feature = "lua-scripting")]
        {
            use std::sync::Mutex;
            use std::time::Duration;

            use t3k_lua::{DefaultNoopHostBridge, LuaHostBridge, LuaSandboxEngine};

            struct CaptureToastBridge {
                inner: DefaultNoopHostBridge,
                captured: Arc<Mutex<String>>,
            }

            impl LuaHostBridge for CaptureToastBridge {
                fn log_info(&self, msg: &str) {
                    *self.captured.lock().unwrap_or_else(|p| p.into_inner()) = msg.to_string();
                }
                fn clipboard_get_text(&self) -> String {
                    self.inner.clipboard_get_text()
                }
            }

            let captured = Arc::new(Mutex::new(String::new()));
            let bridge = Arc::new(CaptureToastBridge {
                inner: DefaultNoopHostBridge,
                captured: Arc::clone(&captured),
            });
            let engine = match LuaSandboxEngine::new(bridge) {
                Ok(e) => e,
                Err(err) => {
                    return ScriptExpansionResult {
                        success: false,
                        output: String::new(),
                        move_left_steps: 0,
                        error: format!("lua_engine_unavailable: {err}"),
                    };
                }
            };
            let args_lua = captures
                .iter()
                .map(|c| format!("{:?}", c))
                .collect::<Vec<_>>()
                .join(", ");
            let wrapped = format!(
                "trigger = {trigger:?}\nmatch = trigger\nclipboard = {clip:?}\nargs = {{{args}}}\nctx = {{ ruleId = {rule_id:?}, trigger = trigger, args = args, clipboard = clipboard }}\nlocal __fn = function()\n{body}\nend\nlocal __res = __fn()\nif __res ~= nil then t3k.log.info(tostring(__res)) elseif output ~= nil then t3k.log.info(tostring(output)) end\n",
                trigger = matched_text,
                clip = clipboard_text,
                args = args_lua,
                rule_id = rule.id,
                body = rule.lua_script,
            );
            let timeout = Duration::from_millis(u64::from(rule.external_script.timeout_ms.max(500)));
            if let Err(err) = engine.execute_script(&wrapped, _safe_perms, timeout, None) {
                return ScriptExpansionResult {
                    success: false,
                    output: String::new(),
                    move_left_steps: 0,
                    error: format!("lua_runtime_error: {err}"),
                };
            }
            let raw_out = captured.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if raw_out.is_empty() {
                return ScriptExpansionResult {
                    success: false,
                    output: String::new(),
                    move_left_steps: 0,
                    error: "lua_empty_output".to_string(),
                };
            }
            let parsed = extract_cursor_placeholders(&raw_out);
            ScriptExpansionResult {
                success: true,
                output: parsed.text,
                move_left_steps: parsed.move_left_steps,
                error: String::new(),
            }
        }

        #[cfg(not(feature = "lua-scripting"))]
        {
            let _ = (matched_text, captures, clipboard_text);
            ScriptExpansionResult {
                success: false,
                output: String::new(),
                move_left_steps: 0,
                error: "lua_runtime_disabled".to_string(),
            }
        }
    }
}

/// 全角字符与中日韩同键位标点 -> 标准半角 ASCII 等价归一化。
pub fn fold_halfwidth(ch: char) -> char {
    let u = ch as u32;
    if (0xFF01..=0xFF5E).contains(&u) {
        return char::from_u32(u - 0xFEE0).unwrap_or(ch);
    }
    if u == 0x3000 {
        return ' ';
    }
    match u {
        0x3001 => '\\',
        0x3002 => '.',
        0x300A => '<',
        0x300B => '>',
        0x3010 => '[',
        0x3011 => ']',
        0x300C | 0x300D | 0x201C | 0x201D => '"',
        0x2018 | 0x2019 => '\'',
        0xFFE5 => '$',
        0x2014 => '-',
        0x2026 => '.',
        0x00B7 => '`',
        _ => ch,
    }
}

/// 拉丁、西欧重音与西里尔字母无区域依赖小写折叠。
pub fn fold_case_lower(ch: char) -> char {
    let u = ch as u32;
    if ch.is_ascii_uppercase() {
        return ch.to_ascii_lowercase();
    }
    if (0x00C0..=0x00D6).contains(&u) || (0x00D8..=0x00DE).contains(&u) {
        return char::from_u32(u + 0x0020).unwrap_or(ch);
    }
    if (0x0410..=0x042F).contains(&u) {
        return char::from_u32(u + 0x0020).unwrap_or(ch);
    }
    if u == 0x0401 {
        return char::from_u32(0x0451).unwrap_or(ch);
    }
    ch
}

/// 拉丁、西欧重音与西里尔字母无区域依赖大写折叠。
pub fn fold_case_upper(ch: char) -> char {
    let u = ch as u32;
    if ch.is_ascii_lowercase() {
        return ch.to_ascii_uppercase();
    }
    if (0x00E0..=0x00F6).contains(&u) || (0x00F8..=0x00FE).contains(&u) {
        return char::from_u32(u - 0x0020).unwrap_or(ch);
    }
    if (0x0430..=0x044F).contains(&u) {
        return char::from_u32(u - 0x0020).unwrap_or(ch);
    }
    if u == 0x0451 {
        return char::from_u32(0x0401).unwrap_or(ch);
    }
    ch
}

pub fn normalize_rule_char(ch: char, case_sensitive: bool, fullwidth_sensitive: bool) -> char {
    let mut c = ch;
    if !fullwidth_sensitive {
        c = fold_halfwidth(c);
    }
    if !case_sensitive {
        c = fold_case_lower(c);
    }
    c
}

pub fn normalize_rule_string(input: &str, case_sensitive: bool, fullwidth_sensitive: bool) -> String {
    input
        .chars()
        .map(|c| normalize_rule_char(c, case_sensitive, fullwidth_sensitive))
        .collect()
}

/// 多语种词首边界字符判定（用于 Delimiter 模式防词尾误触发）。
pub fn is_word_char(ch: char) -> bool {
    let hw = fold_halfwidth(ch);
    let u = hw as u32;
    if hw.is_ascii_alphanumeric() || hw == '_' {
        return true;
    }
    if (0x00C0..=0x024F).contains(&u) && u != 0x00D7 && u != 0x00F7 {
        return true;
    }
    if (0x0400..=0x04FF).contains(&u) {
        return true;
    }
    (0xAC00..=0xD7A3).contains(&u) || (0x3131..=0x318E).contains(&u)
}

#[inline]
pub const fn is_delimiter_char(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{3000}')
}

#[inline]
pub const fn canonical_delimiter_char(ch: char) -> char {
    if ch == '\r' { '\n' } else { ch }
}

/// 统计编辑器退格/左移逻辑步数（`\r\n` 计 1 步，每个 Unicode 标量值计 1 步）。
pub fn count_editor_steps(text: &str) -> usize {
    let mut steps = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && matches!(chars.peek(), Some('\n')) {
            chars.next();
        }
        steps += 1;
    }
    steps
}

/// 判定 Delimiter 触发键是否应在底层钩子同步消费（仅 Tab / Enter，Space 放行防误吞 IME 选词）。
#[inline]
pub const fn should_consume_delimiter_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r')
}

/// 根据分隔键是否已被底层钩子同步消费，计算需发送的有效退格次数。
#[inline]
pub const fn compute_effective_erase_count(
    match_res: &MatchResult,
    delimiter_consumed: bool,
) -> usize {
    if delimiter_consumed && match_res.triggered_by_delimiter {
        match_res.erase_count.saturating_sub(1)
    } else {
        match_res.erase_count
    }
}

/// 判断展开文本是否适合零剪贴板极速 Unicode 直注（短小纯单行 ASCII）。
pub fn is_fast_direct_unicode_candidate(expanded: &str) -> bool {
    if expanded.len() > FAST_DIRECT_UNICODE_MAX_CHARS {
        return false;
    }
    expanded.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

/// 判断模板是否引用了剪贴板宏。
pub fn template_uses_clipboard(template: &str) -> bool {
    template.contains("{{clipboard}}")
        || template.contains("{{clipboard_trim}}")
        || template.contains("{{upper:clipboard}}")
        || template.contains("{{lower:clipboard}}")
        || template.contains("{{upper:clipboard_trim}}")
        || template.contains("{{lower:clipboard_trim}}")
}

// ── 日期数学（Howard Hinnant 公历双向转换，0 外部依赖） ────────────────────────

pub const fn days_from_civil(mut y: i32, m: u32, d: u32) -> i64 {
    if m <= 2 {
        y -= 1;
    }
    let era = (if y >= 0 { y } else { y - 399 }) as i64 / 400;
    let yoe = (y as i64 - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

pub const fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = (yoe as i64 + era * 400) as i32;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    if m <= 2 {
        y += 1;
    }
    (y, m, d)
}

pub const fn compute_weekday(y: i32, m: u32, d: u32) -> usize {
    let z = days_from_civil(y, m, d);
    let w = (z + 4) % 7;
    (if w < 0 { w + 7 } else { w }) as usize
}

pub const fn compute_quarter(month: u32) -> u32 {
    let m = if month < 1 {
        1
    } else if month > 12 {
        12
    } else {
        month
    };
    (m - 1) / 3 + 1
}

pub const fn compute_iso_week(y: i32, m: u32, d: u32) -> u32 {
    let w = compute_weekday(y, m, d) as i64;
    let iso_dow = if w == 0 { 7 } else { w };
    let thursday = days_from_civil(y, m, d) + (4 - iso_dow);
    let (iso_year, _, _) = civil_from_days(thursday);
    let jan1 = days_from_civil(iso_year, 1, 1);
    ((thursday - jan1) / 7 + 1) as u32
}

pub fn shift_date_by_days(base: LocalDateTime, delta_days: i32) -> LocalDateTime {
    let target_days = days_from_civil(base.year, base.month, base.day) + i64::from(delta_days);
    let (year, month, day) = civil_from_days(target_days);
    LocalDateTime {
        year,
        month,
        day,
        weekday: compute_weekday(year, month, day) as i32,
        ..base
    }
}

pub fn format_date_by_pattern(dt: LocalDateTime, pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let bytes = pattern.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &pattern[i..];
        if rest.starts_with("YYYY") {
            out.push_str(&format!("{:04}", dt.year));
            i += 4;
        } else if rest.starts_with("YY") {
            let y2 = ((dt.year % 100) + 100) % 100;
            out.push_str(&format!("{y2:02}"));
            i += 2;
        } else if rest.starts_with("MM") {
            out.push_str(&format!("{:02}", dt.month));
            i += 2;
        } else if rest.starts_with('M') {
            out.push_str(&dt.month.to_string());
            i += 1;
        } else if rest.starts_with("DD") {
            out.push_str(&format!("{:02}", dt.day));
            i += 2;
        } else if rest.starts_with('D') {
            out.push_str(&dt.day.to_string());
            i += 1;
        } else if rest.starts_with("HH") {
            out.push_str(&format!("{:02}", dt.hour));
            i += 2;
        } else if rest.starts_with('H') {
            out.push_str(&dt.hour.to_string());
            i += 1;
        } else if rest.starts_with("mm") {
            out.push_str(&format!("{:02}", dt.minute));
            i += 2;
        } else if rest.starts_with('m') {
            out.push_str(&dt.minute.to_string());
            i += 1;
        } else if rest.starts_with("ss") {
            out.push_str(&format!("{:02}", dt.second));
            i += 2;
        } else if rest.starts_with('s') {
            out.push_str(&dt.second.to_string());
            i += 1;
        } else if rest.starts_with('Q') {
            out.push_str(&compute_quarter(dt.month).to_string());
            i += 1;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn format_localized_weekday(dt: LocalDateTime, locale: &str) -> &'static str {
    let w = if (0..=6).contains(&dt.weekday) {
        dt.weekday as usize
    } else {
        compute_weekday(dt.year, dt.month, dt.day)
    };
    let loc = locale.to_ascii_lowercase();
    if loc.starts_with("zh-tw") || loc.starts_with("zh-hk") || loc.starts_with("zh-mo") {
        ["週日", "週一", "週二", "週三", "週四", "週五", "週六"][w]
    } else if loc.starts_with("zh") {
        ["星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六"][w]
    } else if loc.starts_with("ja") {
        ["日曜日", "月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日"][w]
    } else if loc.starts_with("ko") {
        ["일요일", "월요일", "화요일", "수요일", "목요일", "금요일", "토요일"][w]
    } else {
        [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][w]
    }
}

fn fallback_deterministic_uuid_v4(mut seed: u64) -> String {
    let mut next64 = || -> u64 {
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let hi = (next64() & 0xFFFF_FFFF_FFFF_0FFF) | 0x0000_0000_0000_4000;
    let lo = (next64() & 0x3FFF_FFFF_FFFF_FFFF) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (hi >> 32) as u32,
        ((hi >> 16) & 0xFFFF) as u16,
        (hi & 0xFFFF) as u16,
        ((lo >> 48) & 0xFFFF) as u16,
        lo & 0x0000_FFFF_FFFF_FFFF,
    )
}

fn try_parse_date_offset(token: &str) -> Option<i32> {
    let rest = token.strip_prefix("date")?;
    let (sign, digits_raw) = if let Some(d) = rest.strip_prefix('+') {
        (1i32, d)
    } else {
        let d = rest.strip_prefix('-')?;
        (-1i32, d)
    };
    let digits = digits_raw
        .strip_suffix(['d', 'D'])
        .unwrap_or(digits_raw);
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val: i32 = digits.parse().ok()?;
    if val > 36_500 {
        return None;
    }
    Some(sign * val)
}

fn try_parse_capture_index(token: &str) -> Option<usize> {
    let digits = token
        .strip_prefix("arg")
        .or_else(|| token.strip_prefix('$'))?;
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx: usize = digits.parse().ok()?;
    if (1..=16).contains(&idx) {
        Some(idx - 1)
    } else {
        None
    }
}

fn try_parse_date_format(token: &str) -> Option<(i32, &str)> {
    let (head, pat) = token.split_once(':')?;
    if pat.is_empty() || pat.contains(['\r', '\n', '{', '}']) {
        return None;
    }
    if head == "date" {
        return Some((0, pat));
    }
    let delta = try_parse_date_offset(head)?;
    Some((delta, pat))
}

fn try_parse_capture_date_offset<'a>(
    token: &'a str,
    captures: &[String],
) -> Option<(i32, Option<&'a str>)> {
    let rest = token.strip_prefix("date")?;
    let (sign, tail) = if let Some(d) = rest.strip_prefix('+') {
        (1i32, d)
    } else {
        let d = rest.strip_prefix('-')?;
        (-1i32, d)
    };
    let (head_raw, pat_opt) = match tail.split_once(':') {
        Some((h, p)) => {
            if p.is_empty() || p.contains(['\r', '\n', '{', '}']) {
                return None;
            }
            (h, Some(p))
        }
        None => (tail, None),
    };
    let head = head_raw.strip_suffix(['d', 'D']).unwrap_or(head_raw);
    let idx = try_parse_capture_index(head)?;
    let raw_val = captures.get(idx)?.trim();
    if raw_val.is_empty() || raw_val.len() > 5 || !raw_val.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val: i32 = raw_val.parse().ok()?;
    if val > 36_500 {
        return None;
    }
    Some((sign * val, pat_opt))
}

fn truncate_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => &text[..byte_idx],
        None => text,
    }
}

/// 从任意文本中提取 `$|`、`{{cursor}}` 或 `{cursor}` 光标定位占位符并计算精确左移步数。
pub fn extract_cursor_placeholders(raw: &str) -> ExpandedOutput {
    let mut out = String::with_capacity(raw.len());
    let mut cursor_byte_pos: Option<usize> = None;
    let mut i = 0usize;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with("$|") {
            cursor_byte_pos.get_or_insert(out.len());
            i += 2;
            continue;
        }
        if rest.starts_with("{{cursor}}") {
            cursor_byte_pos.get_or_insert(out.len());
            i += "{{cursor}}".len();
            continue;
        }
        if rest.starts_with("{cursor}") {
            cursor_byte_pos.get_or_insert(out.len());
            i += "{cursor}".len();
            continue;
        }
        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    let move_left_steps = cursor_byte_pos
        .map(|pos| count_editor_steps(&out[pos..]))
        .unwrap_or(0);
    ExpandedOutput {
        text: out,
        move_left_steps,
    }
}

/// 单遍扫描动态宏展开器：
/// - 完整支持 `$|`、`{{cursor}}` 光标定位占位符；
/// - 完整支持日期时间、原子片段、相对偏移、自定义格式、捕获组与剪贴板宏；
/// - 绝对单遍扫描，彻底免疫剪贴板内容递归宏展开注入漏洞。
pub fn expand_template_with_context(
    template: &str,
    ctx: &TemplateExpansionContext<'_>,
) -> ExpandedOutput {
    let mut out = String::with_capacity(template.len() + 48);
    let mut cursor_byte_pos: Option<usize> = None;
    let base_ts = if ctx.now.unix_seconds != 0 {
        ctx.now.unix_seconds
    } else {
        days_from_civil(ctx.now.year, ctx.now.month, ctx.now.day) * 86_400
            + i64::from(ctx.now.hour) * 3600
            + i64::from(ctx.now.minute) * 60
            + i64::from(ctx.now.second)
    };
    let mut uuid_seed = base_ts as u64;

    let mut i = 0usize;
    while i < template.len() {
        let rest = &template[i..];
        // 光标定位简写占位符 $|
        if rest.starts_with("$|") {
            cursor_byte_pos.get_or_insert(out.len());
            i += 2;
            continue;
        }
        if rest.starts_with("{{")
            && let Some(rel_close) = rest[2..].find("}}")
            && rel_close <= MAX_MACRO_TOKEN_LEN
        {
            let token = &rest[2..2 + rel_close];
            let next_i = i + 2 + rel_close + 2;
            match token {
                "cursor" => {
                    cursor_byte_pos.get_or_insert(out.len());
                    i = next_i;
                    continue;
                }
                "date" => {
                    out.push_str(&format!(
                        "{:04}-{:02}-{:02}",
                        ctx.now.year, ctx.now.month, ctx.now.day
                    ));
                    i = next_i;
                    continue;
                }
                "date_compact" => {
                    out.push_str(&format!(
                        "{:04}{:02}{:02}",
                        ctx.now.year, ctx.now.month, ctx.now.day
                    ));
                    i = next_i;
                    continue;
                }
                "date_slash" => {
                    out.push_str(&format!(
                        "{:04}/{:02}/{:02}",
                        ctx.now.year, ctx.now.month, ctx.now.day
                    ));
                    i = next_i;
                    continue;
                }
                "time" => {
                    out.push_str(&format!("{:02}:{:02}", ctx.now.hour, ctx.now.minute));
                    i = next_i;
                    continue;
                }
                "time_sec" => {
                    out.push_str(&format!(
                        "{:02}:{:02}:{:02}",
                        ctx.now.hour, ctx.now.minute, ctx.now.second
                    ));
                    i = next_i;
                    continue;
                }
                "datetime" => {
                    out.push_str(&format!(
                        "{:04}-{:02}-{:02} {:02}:{:02}",
                        ctx.now.year, ctx.now.month, ctx.now.day, ctx.now.hour, ctx.now.minute
                    ));
                    i = next_i;
                    continue;
                }
                "weekday" => {
                    out.push_str(format_localized_weekday(ctx.now, ctx.locale_code));
                    i = next_i;
                    continue;
                }
                "year" => {
                    out.push_str(&format!("{:04}", ctx.now.year));
                    i = next_i;
                    continue;
                }
                "year2" => {
                    let y2 = ((ctx.now.year % 100) + 100) % 100;
                    out.push_str(&format!("{y2:02}"));
                    i = next_i;
                    continue;
                }
                "month" => {
                    out.push_str(&format!("{:02}", ctx.now.month));
                    i = next_i;
                    continue;
                }
                "month_num" => {
                    out.push_str(&ctx.now.month.to_string());
                    i = next_i;
                    continue;
                }
                "day" => {
                    out.push_str(&format!("{:02}", ctx.now.day));
                    i = next_i;
                    continue;
                }
                "day_num" => {
                    out.push_str(&ctx.now.day.to_string());
                    i = next_i;
                    continue;
                }
                "hour" => {
                    out.push_str(&format!("{:02}", ctx.now.hour));
                    i = next_i;
                    continue;
                }
                "minute" => {
                    out.push_str(&format!("{:02}", ctx.now.minute));
                    i = next_i;
                    continue;
                }
                "second" => {
                    out.push_str(&format!("{:02}", ctx.now.second));
                    i = next_i;
                    continue;
                }
                "quarter" => {
                    out.push_str(&format!("Q{}", compute_quarter(ctx.now.month)));
                    i = next_i;
                    continue;
                }
                "week" => {
                    out.push_str(&format!(
                        "W{:02}",
                        compute_iso_week(ctx.now.year, ctx.now.month, ctx.now.day)
                    ));
                    i = next_i;
                    continue;
                }
                "timestamp" => {
                    out.push_str(&base_ts.to_string());
                    i = next_i;
                    continue;
                }
                "user" => {
                    out.push_str(truncate_chars(ctx.user_name, 128));
                    i = next_i;
                    continue;
                }
                "match" => {
                    out.push_str(ctx.matched_text);
                    i = next_i;
                    continue;
                }
                "uuid" => {
                    if let Some(uuid_gen) = ctx.uuid_generator {
                        out.push_str(&uuid_gen());
                    } else {
                        uuid_seed = uuid_seed.wrapping_add(1);
                        out.push_str(&fallback_deterministic_uuid_v4(uuid_seed));
                    }
                    i = next_i;
                    continue;
                }
                "clipboard" => {
                    out.push_str(truncate_chars(ctx.clipboard_text, ctx.max_clipboard_chars));
                    i = next_i;
                    continue;
                }
                "clipboard_trim" => {
                    out.push_str(truncate_chars(
                        ctx.clipboard_text.trim(),
                        ctx.max_clipboard_chars,
                    ));
                    i = next_i;
                    continue;
                }
                "upper:clipboard" => {
                    let s = truncate_chars(ctx.clipboard_text, ctx.max_clipboard_chars);
                    out.extend(s.chars().map(fold_case_upper));
                    i = next_i;
                    continue;
                }
                "lower:clipboard" => {
                    let s = truncate_chars(ctx.clipboard_text, ctx.max_clipboard_chars);
                    out.extend(s.chars().map(fold_case_lower));
                    i = next_i;
                    continue;
                }
                "upper:clipboard_trim" => {
                    let s = truncate_chars(ctx.clipboard_text.trim(), ctx.max_clipboard_chars);
                    out.extend(s.chars().map(fold_case_upper));
                    i = next_i;
                    continue;
                }
                "lower:clipboard_trim" => {
                    let s = truncate_chars(ctx.clipboard_text.trim(), ctx.max_clipboard_chars);
                    out.extend(s.chars().map(fold_case_lower));
                    i = next_i;
                    continue;
                }
                other => {
                    if let Some(idx) = try_parse_capture_index(other) {
                        if let Some(val) = ctx.captures.get(idx) {
                            out.push_str(val);
                        }
                        i = next_i;
                        continue;
                    }
                    if let Some((delta, pat_opt)) = try_parse_capture_date_offset(other, ctx.captures)
                    {
                        let target = if delta == 0 {
                            ctx.now
                        } else {
                            shift_date_by_days(ctx.now, delta)
                        };
                        match pat_opt {
                            Some(pat) => out.push_str(&format_date_by_pattern(target, pat)),
                            None => out.push_str(&format!(
                                "{:04}-{:02}-{:02}",
                                target.year, target.month, target.day
                            )),
                        }
                        i = next_i;
                        continue;
                    }
                    if let Some((delta, pat)) = try_parse_date_format(other) {
                        let target = if delta == 0 {
                            ctx.now
                        } else {
                            shift_date_by_days(ctx.now, delta)
                        };
                        out.push_str(&format_date_by_pattern(target, pat));
                        i = next_i;
                        continue;
                    }
                    if let Some(delta) = try_parse_date_offset(other) {
                        let target = shift_date_by_days(ctx.now, delta);
                        out.push_str(&format!(
                            "{:04}-{:02}-{:02}",
                            target.year, target.month, target.day
                        ));
                        i = next_i;
                        continue;
                    }
                }
            }
        }

        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    let move_left_steps = cursor_byte_pos
        .map(|pos| count_editor_steps(&out[pos..]))
        .unwrap_or(0);
    ExpandedOutput {
        text: out,
        move_left_steps,
    }
}

/// 在 Delimiter 边界触发后按 `keep_delimiter` 策略补回分隔符并同步修正光标左移步数。
pub fn apply_delimiter_retention(expanded: &mut ExpandedOutput, match_res: &MatchResult) {
    if !match_res.triggered_by_delimiter || !match_res.rule.keep_delimiter {
        return;
    }
    if let Some(ch) = match_res.delimiter_char {
        expanded.text.push(ch);
        if expanded.move_left_steps > 0 {
            expanded.move_left_steps += 1;
        }
    }
}

/// 将通配符模板（如 `date-*`）编译为尾部锚定正则。
fn build_wildcard_regex_pattern(wildcard: &str) -> String {
    let mut out = String::with_capacity(wildcard.len() * 2 + 32);
    let chars: Vec<char> = wildcard.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                while i + 1 < chars.len() && chars[i + 1] == '*' {
                    i += 1;
                }
                if i + 1 == chars.len() {
                    out.push_str(r"([^ \t\r\n\u{3000}]+)");
                } else {
                    out.push_str(r"([^ \t\r\n\u{3000}]+?)");
                }
            }
            '?' => out.push_str(r"([^ \t\r\n\u{3000}])"),
            c => {
                out.push_str(&regex::escape(&c.to_string()));
            }
        }
        i += 1;
    }
    out.push('$');
    out
}

fn build_tail_anchored_regex_pattern(raw: &str) -> String {
    let has_unescaped_dollar = raw.ends_with('$') && {
        let backslashes = raw[..raw.len() - 1]
            .chars()
            .rev()
            .take_while(|&c| c == '\\')
            .count();
        backslashes.is_multiple_of(2)
    };
    if has_unescaped_dollar && !raw.contains('|') {
        raw.to_string()
    } else {
        format!("(?:{raw})$")
    }
}

/// 校验正则表达式在尾部锚定模式下是否合法可编译。
pub fn validate_regex_pattern(pattern: &str, case_sensitive: bool) -> Result<(), &'static str> {
    if pattern.is_empty() {
        return Err("empty_trigger");
    }
    if pattern.chars().count() > MAX_REGEX_PATTERN_LEN {
        return Err("trigger_too_long");
    }
    let anchored = build_tail_anchored_regex_pattern(pattern);
    RegexBuilder::new(&anchored)
        .case_insensitive(!case_sensitive)
        .build()
        .map(|_| ())
        .map_err(|_| "invalid_regex")
}

struct CompiledRule {
    rule: TextExpanderRule,
    trigger_chars: Vec<char>,
    normalized_trigger: Vec<char>,
    compiled_regex: Option<Regex>,
    trigger_steps: usize,
    literal_len: usize,
    requires_word_boundary_before: bool,
}

/// 滑动窗口触发词匹配引擎（零 Win32 依赖，支持 `#523` `AppScopeMode` 多态分发与最长匹配优先）。
#[derive(Default)]
pub struct TextExpanderMatcher {
    rules: Vec<CompiledRule>,
    buffer: Vec<char>,
    has_dynamic_rules: bool,
}

impl TextExpanderMatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// 重载规则列表，按 `Whitelist > Blacklist > All`，`Exact > Wildcard > Regex`，字面长度降序稳定排序。
    pub fn set_rules(&mut self, rules: Vec<TextExpanderRule>) {
        self.rules.clear();
        self.has_dynamic_rules = false;

        for rule in rules {
            if !rule.enabled || rule.trigger.is_empty() {
                continue;
            }
            let trigger_chars: Vec<char> = rule.trigger.chars().collect();
            if trigger_chars.is_empty() {
                continue;
            }
            let requires_word_boundary_before = is_word_char(trigger_chars[0]);

            let compiled = match rule.match_mode {
                MatchMode::Exact => {
                    if trigger_chars.len() > MAX_BUFFER_LEN {
                        continue;
                    }
                    let normalized_trigger: Vec<char> = trigger_chars
                        .iter()
                        .map(|&c| {
                            normalize_rule_char(c, rule.case_sensitive, rule.fullwidth_sensitive)
                        })
                        .collect();
                    let trigger_steps = count_editor_steps(&rule.trigger);
                    let literal_len = trigger_chars.len();
                    CompiledRule {
                        rule,
                        trigger_chars,
                        normalized_trigger,
                        compiled_regex: None,
                        trigger_steps,
                        literal_len,
                        requires_word_boundary_before,
                    }
                }
                MatchMode::Wildcard => {
                    if trigger_chars.len() > MAX_BUFFER_LEN
                        || !trigger_chars.iter().any(|&c| c != '*' && c != '?')
                    {
                        continue;
                    }
                    let norm_wild = normalize_rule_string(
                        &rule.trigger,
                        rule.case_sensitive,
                        rule.fullwidth_sensitive,
                    );
                    let pat = build_wildcard_regex_pattern(&norm_wild);
                    let Ok(re) = Regex::new(&pat) else {
                        continue;
                    };
                    let literal_len = trigger_chars
                        .iter()
                        .filter(|&&c| c != '*' && c != '?')
                        .count();
                    self.has_dynamic_rules = true;
                    CompiledRule {
                        rule,
                        trigger_chars,
                        normalized_trigger: Vec::new(),
                        compiled_regex: Some(re),
                        trigger_steps: 0,
                        literal_len,
                        requires_word_boundary_before,
                    }
                }
                MatchMode::Regex => {
                    if trigger_chars.len() > MAX_REGEX_PATTERN_LEN {
                        continue;
                    }
                    let anchored = build_tail_anchored_regex_pattern(&rule.trigger);
                    let Ok(re) = RegexBuilder::new(&anchored)
                        .case_insensitive(!rule.case_sensitive)
                        .build()
                    else {
                        continue;
                    };
                    let literal_len = trigger_chars.len();
                    self.has_dynamic_rules = true;
                    CompiledRule {
                        rule,
                        trigger_chars,
                        normalized_trigger: Vec::new(),
                        compiled_regex: Some(re),
                        trigger_steps: 0,
                        literal_len,
                        requires_word_boundary_before,
                    }
                }
            };
            self.rules.push(compiled);
        }

        self.rules.sort_by(|a, b| {
            a.rule
                .app_scope_mode
                .specificity_rank()
                .cmp(&b.rule.app_scope_mode.specificity_rank())
                .then_with(|| {
                    a.rule
                        .match_mode
                        .priority_rank()
                        .cmp(&b.rule.match_mode.priority_rank())
                })
                .then_with(|| b.literal_len.cmp(&a.literal_len))
                .then_with(|| b.trigger_chars.len().cmp(&a.trigger_chars.len()))
        });
    }

    pub fn active_rule_count(&self) -> usize {
        self.rules.len()
    }

    pub fn has_dynamic_rules(&self) -> bool {
        self.has_dynamic_rules
    }

    pub fn buffer(&self) -> String {
        self.buffer.iter().collect()
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    pub fn backspace(&mut self) {
        let _ = self.buffer.pop();
    }

    fn append_char(&mut self, ch: char) {
        self.buffer.push(ch);
        if self.buffer.len() > MAX_BUFFER_LEN {
            let excess = self.buffer.len() - MAX_BUFFER_LEN;
            self.buffer.drain(0..excess);
        }
    }

    /// 推送单个键入字符并先检查模块级 11 个敏感进程与全局黑名单最高一票否决权。
    pub fn push_char_with_policy(
        &mut self,
        ch: char,
        active_process: &str,
        settings: &TextExpanderSettings,
    ) -> Option<MatchResult> {
        if !settings.enabled || is_globally_vetoed_process(settings, active_process) {
            self.clear();
            return None;
        }
        self.push_char(ch, active_process)
    }

    /// 推送单个键入字符并按 `AppScopeMode` 多态分发尝试匹配触发词。
    pub fn push_char(&mut self, ch: char, active_process: &str) -> Option<MatchResult> {
        if ch == '\0' {
            return None;
        }

        if is_delimiter_char(ch) {
            if let Some(mut hit) = self.match_suffix(TriggerMode::Delimiter, true, active_process) {
                hit.erase_count += 1;
                hit.delimiter_char = Some(canonical_delimiter_char(ch));
                hit.triggered_by_delimiter = true;
                self.buffer.clear();
                return Some(hit);
            }

            self.append_char(ch);

            if let Some(hit) = self.match_suffix(TriggerMode::Immediate, false, active_process) {
                self.buffer.clear();
                return Some(hit);
            }
            return None;
        }

        self.append_char(ch);

        if let Some(hit) = self.match_suffix(TriggerMode::Immediate, false, active_process) {
            self.buffer.clear();
            return Some(hit);
        }
        None
    }

    /// 沙箱试跑辅助：用单条规则草稿对示例输入执行匹配。
    pub fn match_sample_input(
        mut rule: TextExpanderRule,
        sample_input: &str,
        active_process: &str,
    ) -> Option<MatchResult> {
        if sample_input.is_empty() || rule.trigger.is_empty() {
            return None;
        }
        rule.enabled = true;
        let is_delim = rule.mode == TriggerMode::Delimiter;
        let mut matcher = Self::new();
        matcher.set_rules(vec![rule]);
        if matcher.active_rule_count() == 0 {
            return None;
        }

        let mut last_hit = None;
        for ch in sample_input.chars() {
            if let Some(hit) = matcher.push_char(ch, active_process) {
                last_hit = Some(hit);
            }
        }
        if last_hit.is_some() {
            return last_hit;
        }
        if is_delim
            && !sample_input.chars().last().is_some_and(is_delimiter_char)
            && let Some(mut hit) = matcher.push_char(' ', active_process)
        {
            hit.erase_count = count_editor_steps(&hit.matched_text);
            hit.delimiter_char = None;
            hit.triggered_by_delimiter = false;
            return Some(hit);
        }
        None
    }

    fn match_suffix(
        &self,
        target_mode: TriggerMode,
        check_word_boundary: bool,
        active_process: &str,
    ) -> Option<MatchResult> {
        let buf_len = self.buffer.len();
        if buf_len == 0 {
            return None;
        }

        let mut raw_str_cache: Option<String> = None;
        let mut hw_str_cache: Option<String> = None;
        let mut ci_hw_str_cache: Option<String> = None;
        let mut ci_fw_str_cache: Option<String> = None;

        for entry in &self.rules {
            if entry.rule.mode != target_mode {
                continue;
            }
            if !rule_applies_to_process(&entry.rule, active_process) {
                continue;
            }

            if entry.rule.match_mode == MatchMode::Exact {
                let trig_len = entry.trigger_chars.len();
                if trig_len == 0 || buf_len < trig_len {
                    continue;
                }
                let start_pos = buf_len - trig_len;
                if check_word_boundary
                    && entry.requires_word_boundary_before
                    && start_pos > 0
                    && is_word_char(self.buffer[start_pos - 1])
                {
                    continue;
                }

                let mut matched = true;
                for i in 0..trig_len {
                    let norm_in = normalize_rule_char(
                        self.buffer[start_pos + i],
                        entry.rule.case_sensitive,
                        entry.rule.fullwidth_sensitive,
                    );
                    if norm_in != entry.normalized_trigger[i] {
                        matched = false;
                        break;
                    }
                }
                if matched {
                    let matched_text: String = self.buffer[start_pos..].iter().collect();
                    let matched_char_count = trig_len;
                    return Some(MatchResult {
                        rule: entry.rule.clone(),
                        erase_count: entry.trigger_steps,
                        delimiter_char: None,
                        triggered_by_delimiter: false,
                        matched_text,
                        matched_char_count,
                        captures: Vec::new(),
                    });
                }
                continue;
            }

            let Some(ref re) = entry.compiled_regex else {
                continue;
            };

            let subject: &str = match entry.rule.match_mode {
                MatchMode::Wildcard => match (entry.rule.case_sensitive, entry.rule.fullwidth_sensitive) {
                    (false, false) => ci_hw_str_cache.get_or_insert_with(|| {
                        self.buffer
                            .iter()
                            .map(|&c| normalize_rule_char(c, false, false))
                            .collect()
                    }),
                    (false, true) => ci_fw_str_cache.get_or_insert_with(|| {
                        self.buffer
                            .iter()
                            .map(|&c| normalize_rule_char(c, false, true))
                            .collect()
                    }),
                    (true, false) => hw_str_cache.get_or_insert_with(|| {
                        self.buffer
                            .iter()
                            .map(|&c| normalize_rule_char(c, true, false))
                            .collect()
                    }),
                    (true, true) => {
                        raw_str_cache.get_or_insert_with(|| self.buffer.iter().collect())
                    }
                },
                MatchMode::Regex if !entry.rule.fullwidth_sensitive => {
                    hw_str_cache.get_or_insert_with(|| {
                        self.buffer
                            .iter()
                            .map(|&c| normalize_rule_char(c, true, false))
                            .collect()
                    })
                }
                _ => raw_str_cache.get_or_insert_with(|| self.buffer.iter().collect()),
            };

            let Some(caps) = re.captures(subject) else {
                continue;
            };
            let Some(m0) = caps.get(0) else {
                continue;
            };
            if m0.end() != subject.len() || m0.is_empty() {
                continue;
            }

            let start_char = subject[..m0.start()].chars().count();
            let match_char_len = m0.as_str().chars().count();
            if start_char + match_char_len != buf_len {
                continue;
            }
            if check_word_boundary
                && entry.requires_word_boundary_before
                && start_char > 0
                && is_word_char(self.buffer[start_char - 1])
            {
                continue;
            }

            let matched_text: String = self.buffer[start_char..].iter().collect();
            let mut extracted_caps = Vec::with_capacity(caps.len().saturating_sub(1));
            for g in 1..caps.len() {
                if let Some(mg) = caps.get(g) {
                    let g_start = subject[..mg.start()].chars().count();
                    let g_len = mg.as_str().chars().count();
                    if g_start + g_len <= buf_len {
                        extracted_caps.push(self.buffer[g_start..g_start + g_len].iter().collect());
                    } else {
                        extracted_caps.push(String::new());
                    }
                } else {
                    extracted_caps.push(String::new());
                }
            }

            let erase_count = count_editor_steps(&matched_text);
            return Some(MatchResult {
                rule: entry.rule.clone(),
                erase_count,
                delimiter_char: None,
                triggered_by_delimiter: false,
                matched_text,
                matched_char_count: match_char_len,
                captures: extracted_caps,
            });
        }

        None
    }
}

/// 统一规则展开求值入口（组合静态宏模板、可选 Lua 动态求值器与外部脚本管道执行器）。
pub fn evaluate_rule_expansion(
    rule: &TextExpanderRule,
    matched_text: &str,
    captures: &[String],
    clipboard_text: &str,
    now: LocalDateTime,
    locale_code: &str,
    evaluator: Option<&Arc<dyn DynamicTemplateEvaluator>>,
) -> ScriptExpansionResult {
    evaluate_rule_expansion_with_external_runner(
        rule,
        matched_text,
        captures,
        clipboard_text,
        now,
        locale_code,
        evaluator,
        None,
    )
}

/// 支持注入独立外部脚本执行器回调的规则展开求值入口。
#[allow(clippy::too_many_arguments)]
pub fn evaluate_rule_expansion_with_external_runner(
    rule: &TextExpanderRule,
    matched_text: &str,
    captures: &[String],
    clipboard_text: &str,
    now: LocalDateTime,
    locale_code: &str,
    evaluator: Option<&Arc<dyn DynamicTemplateEvaluator>>,
    external_runner: Option<&ExternalScriptRunner>,
) -> ScriptExpansionResult {
    match rule.content_mode {
        ContentMode::Text => {
            let current_user = resolve_current_user_name();
            let ctx = TemplateExpansionContext {
                now,
                clipboard_text,
                user_name: &current_user,
                locale_code,
                max_clipboard_chars: DEFAULT_MAX_CLIPBOARD_CHARS,
                matched_text,
                captures,
                uuid_generator: None,
            };
            let expanded = expand_template_with_context(&rule.replacement, &ctx);
            ScriptExpansionResult {
                success: true,
                output: expanded.text,
                move_left_steps: expanded.move_left_steps,
                error: String::new(),
            }
        }
        ContentMode::Lua => {
            if let Some(eval) = evaluator {
                eval.evaluate_lua(rule, matched_text, captures, clipboard_text)
            } else {
                DefaultLuaTemplateEvaluator.evaluate_lua(rule, matched_text, captures, clipboard_text)
            }
        }
        ContentMode::ExternalScript => {
            if let Some(runner) = external_runner {
                runner(rule, matched_text, captures, clipboard_text)
            } else if let Some(eval) = evaluator {
                eval.evaluate_external_script(rule, matched_text, captures, clipboard_text)
            } else {
                run_builtin_external_script(rule, matched_text, captures, clipboard_text)
            }
        }
    }
}
