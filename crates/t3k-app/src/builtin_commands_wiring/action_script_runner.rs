//! 动作流与快捷短语脚本执行适配层（Lua 可信求值器 + `ActionScriptRunner` 外部解释器管道桥接）。
//!
//! 职责边界：
//! 1. **TextExpander `DynamicTemplateEvaluator` 实现 (`HostTextExpanderLuaEvaluator`)**：
//!    - `evaluate_lua`：完整注入 `trigger`、`match`、`clipboard`、`args` 及 `ctx = { ruleId, trigger, args, clipboard }`；
//!    - `evaluate_external_script`：按 `#118`/`#123` 跨工作区统一契约签名，接入 `t3k_actions::script_runner`
//!      多解释器发现、2MB 管道、Job Object 超时强杀与 `pwsh -> powershell` 自动回退；
//! 2. **动作流步骤脚本执行**：
//!    - `run_trusted_lua_inline` / `run_named_lua_step` (`lua:<name>`)；
//!    - `run_workflow_external_script`（消费 `wf.external_script` 与 `wf.external_interpreter_path`，兼容旧 `wf.step_pattern`）。

use std::collections::HashMap;
use std::path::Path;

use t3k_actions::WorkflowDefinition;
pub use t3k_actions::script_runner::{
    DetectedInterpreter, ExternalScriptRunResult, ExternalScriptSpec,
    detect_installed_interpreters, effective_external_interpreter_path,
    external_script_spec_from_json, external_script_spec_to_json, normalize_external_interpreter,
    resolve_external_interpreter, run_external_script_with_pipe,
};
use t3k_text_expander::{
    DynamicTemplateEvaluator, ScriptExpansionResult, TextExpanderRule,
    extract_cursor_placeholders,
};

/// 环境变量传递剪贴板文本时的最大安全字节数（对齐 `main` 8KB 护栏）。
const MAX_ENV_CLIPBOARD_BYTES: usize = 8 * 1024;
/// 环境变量传递正则捕获组的最大数量（`TOOLS3000_ARG1`..`TOOLS3000_ARG16`）。
const MAX_ENV_CAPTURE_ARGS: usize = 16;

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// 构造快捷短语外部脚本执行所需的 `TOOLS3000_*` 环境变量集合。
pub fn build_text_expander_script_env(
    rule: &TextExpanderRule,
    matched_text: &str,
    captures: &[String],
    clipboard_text: &str,
) -> HashMap<String, String> {
    let mut env = HashMap::new();
    env.insert("TOOLS3000_RULE_ID".to_string(), rule.id.clone());
    env.insert("TOOLS3000_TRIGGER".to_string(), matched_text.to_string());
    env.insert(
        "TOOLS3000_ARG_COUNT".to_string(),
        captures.len().min(MAX_ENV_CAPTURE_ARGS).to_string(),
    );
    for (idx, cap) in captures.iter().take(MAX_ENV_CAPTURE_ARGS).enumerate() {
        env.insert(format!("TOOLS3000_ARG{}", idx + 1), cap.clone());
    }
    if !clipboard_text.is_empty() {
        env.insert(
            "TOOLS3000_CLIPBOARD".to_string(),
            truncate_utf8_bytes(clipboard_text, MAX_ENV_CLIPBOARD_BYTES),
        );
    }
    env.insert("PYTHONIOENCODING".to_string(), "utf-8".to_string());
    env.insert("PYTHONUTF8".to_string(), "1".to_string());
    env
}

/// 按 `TextExpanderRule::external_script` 映射外部脚本规范并执行（含 `pwsh -> powershell` 自动回退）。
pub fn run_text_expander_external_script(
    rule: &TextExpanderRule,
    matched_text: &str,
    captures: &[String],
    clipboard_text: &str,
) -> ScriptExpansionResult {
    let code = rule.external_script.code.trim();
    if code.is_empty() {
        return ScriptExpansionResult {
            success: false,
            output: String::new(),
            move_left_steps: 0,
            error: "empty_external_script".to_string(),
        };
    }

    let raw_lang = rule.external_script.language.trim();
    let interp = if raw_lang.is_empty() {
        "powershell".to_string()
    } else {
        normalize_external_interpreter(raw_lang)
    };
    let custom_path = rule.external_script.interpreter_path.trim().to_string();
    let mut spec = ExternalScriptSpec {
        interpreter: interp.clone(),
        interpreter_path: custom_path.clone(),
        external_interpreter_path: custom_path.clone(),
        script_path: String::new(),
        script_code: rule.external_script.code.clone(),
        args: String::new(),
        timeout_ms: rule.external_script.timeout_ms,
    };

    let env = build_text_expander_script_env(rule, matched_text, captures, clipboard_text);
    let mut res = run_external_script_with_pipe(&spec, matched_text, &env);
    if !res.success
        && custom_path.is_empty()
        && interp == "pwsh"
        && res.error.starts_with("interpreter_not_found")
    {
        spec.interpreter = "powershell".to_string();
        res = run_external_script_with_pipe(&spec, matched_text, &env);
    }

    if res.success {
        let trimmed = res.stdout_utf8.trim_end_matches(['\r', '\n']);
        let parsed = extract_cursor_placeholders(trimmed);
        ScriptExpansionResult {
            success: true,
            output: parsed.text,
            move_left_steps: parsed.move_left_steps,
            error: String::new(),
        }
    } else {
        let err = if !res.error.is_empty() {
            res.error
        } else if !res.stderr_utf8.trim().is_empty() {
            res.stderr_utf8.trim().to_string()
        } else {
            format!("external_script_exit_{}", res.exit_code)
        };
        ScriptExpansionResult {
            success: false,
            output: String::new(),
            move_left_steps: 0,
            error: err,
        }
    }
}

/// 宿主侧 `TextExpander` 动态模板求值器（同时支持可信 Lua 5.4 与多解释器外部脚本）。
pub struct HostTextExpanderLuaEvaluator;

impl DynamicTemplateEvaluator for HostTextExpanderLuaEvaluator {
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
        let mut vars = HashMap::new();
        vars.insert("ruleId".to_string(), rule.id.clone());
        vars.insert("trigger".to_string(), matched_text.to_string());
        vars.insert("match".to_string(), matched_text.to_string());
        vars.insert("clipboard".to_string(), clipboard_text.to_string());
        for (idx, cap) in captures.iter().enumerate() {
            vars.insert(format!("cap{idx}"), cap.clone());
        }
        let args_lua = captures
            .iter()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let wrapped = format!(
            "trigger = {trigger:?}\n\
             match = trigger\n\
             clipboard = {clip:?}\n\
             args = {{{args}}}\n\
             ctx = {{ ruleId = {rule_id:?}, trigger = trigger, args = args, clipboard = clipboard }}\n\
             {body}",
            trigger = matched_text,
            clip = clipboard_text,
            args = args_lua,
            rule_id = rule.id,
            body = rule.lua_script,
        );
        let timeout_ms = u64::from(rule.external_script.timeout_ms.max(500));
        match run_trusted_lua_inline_with_timeout(&wrapped, matched_text, &vars, timeout_ms) {
            Ok(raw_out) => {
                let parsed = extract_cursor_placeholders(&raw_out);
                ScriptExpansionResult {
                    success: true,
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

    fn evaluate_external_script(
        &self,
        rule: &TextExpanderRule,
        matched_text: &str,
        captures: &[String],
        clipboard_text: &str,
    ) -> ScriptExpansionResult {
        run_text_expander_external_script(rule, matched_text, captures, clipboard_text)
    }
}

/// 在宿主可信 Lua 5.4 沙箱内执行内联脚本（默认 5000ms 超时）。
pub fn run_trusted_lua_inline(
    script: &str,
    input: &str,
    vars: &HashMap<String, String>,
) -> Result<String, String> {
    run_trusted_lua_inline_with_timeout(script, input, vars, 5_000)
}

/// 在宿主可信 Lua 5.4 沙箱内执行内联脚本（支持自定义超时与 `input`/`vars`/`output` 契约）。
pub fn run_trusted_lua_inline_with_timeout(
    script: &str,
    input: &str,
    vars: &HashMap<String, String>,
    timeout_ms: u64,
) -> Result<String, String> {
    let trimmed = script.trim();
    if trimmed.is_empty() {
        return Ok(input.to_string());
    }
    #[cfg(feature = "lua-runtime")]
    {
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use t3k_lua::{DefaultNoopHostBridge, LuaHostBridge, LuaPermission, LuaSandboxEngine};

        struct CaptureOutputBridge {
            captured: Arc<Mutex<Vec<String>>>,
        }

        impl LuaHostBridge for CaptureOutputBridge {
            fn log_info(&self, msg: &str) {
                self.captured
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(msg.to_string());
            }

            fn clipboard_get_text(&self) -> String {
                super::read_current_clipboard_unicode_text()
                    .unwrap_or_else(|| DefaultNoopHostBridge.clipboard_get_text())
            }
        }

        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let bridge = Arc::new(CaptureOutputBridge {
            captured: Arc::clone(&captured),
        });
        let engine = LuaSandboxEngine::new(bridge)
            .map_err(|e| format!("lua_engine_unavailable: {e}"))?;

        let mut preamble = String::new();
        preamble.push_str(&format!("input = {input:?}\nvars = {{}}\n"));
        for (k, v) in vars {
            if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                preamble.push_str(&format!("vars[{k:?}] = {v:?}\n"));
            }
        }
        let full_code = format!(
            "{preamble}local __fn = function()\n{trimmed}\nend\nlocal __res = __fn()\nif __res ~= nil then t3k.log.info(tostring(__res)) elseif output ~= nil then t3k.log.info(tostring(output)) end\n"
        );
        let perms = LuaPermission(LuaPermission::SAFE.0 | LuaPermission::CLIPBOARD.0);
        engine
            .execute_script(&full_code, perms, Duration::from_millis(timeout_ms.max(200)), None)
            .map_err(|e| e.to_string())?;

        let lines = captured.lock().unwrap_or_else(|p| p.into_inner());
        Ok(lines.last().cloned().unwrap_or_default())
    }
    #[cfg(not(feature = "lua-runtime"))]
    {
        let _ = (vars, timeout_ms);
        Err("lua_runtime_disabled".to_string())
    }
}

/// 执行动作流 `lua:<name>` 命名脚本步骤：依次检索 `data_dir/lua_steps/<name>.lua`、
/// `data_dir/scripts/<name>.lua` 或回退 `wf.lua_script` / `wf.step_replacement`。
pub fn run_named_lua_step(
    step_name: &str,
    input: &str,
    wf: &WorkflowDefinition,
    vars: &HashMap<String, String>,
    data_dir: &Path,
) -> Result<String, String> {
    let safe_name = step_name.trim();
    if safe_name.is_empty()
        || safe_name.contains("..")
        || safe_name.contains('/')
        || safe_name.contains('\\')
    {
        return Err(format!("invalid_lua_step_name:{safe_name}"));
    }

    let candidates = [
        data_dir.join("lua_steps").join(format!("{safe_name}.lua")),
        data_dir.join("scripts").join(format!("{safe_name}.lua")),
        data_dir.join("plugins").join("lua").join(format!("{safe_name}.lua")),
    ];
    for p in &candidates {
        if p.is_file()
            && let Ok(code) = std::fs::read_to_string(p)
            && !code.trim().is_empty()
        {
            return run_trusted_lua_inline(&code, input, vars);
        }
    }

    if !wf.lua_script.trim().is_empty() {
        return run_trusted_lua_inline(&wf.lua_script, input, vars);
    }
    if !wf.step_replacement.trim().is_empty() {
        return run_trusted_lua_inline(&wf.step_replacement, input, vars);
    }
    Err(format!("lua_step_not_found:{safe_name}"))
}

/// 执行动作流 `external_script` 步骤（消费 `wf.external_script` + `wf.external_interpreter_path`，
/// 兼容旧版仅填 `wf.step_pattern` 脚本路径的配置，并注入 `TOOLS3000_*` 环境变量）。
pub fn run_workflow_external_script(
    input: &str,
    wf: &WorkflowDefinition,
    vars: &HashMap<String, String>,
    foreground_exe: &str,
) -> Result<String, String> {
    let mut spec = wf.external_script.clone();
    if spec.external_interpreter_path.trim().is_empty()
        && !wf.external_interpreter_path.trim().is_empty()
    {
        spec.external_interpreter_path = wf.external_interpreter_path.trim().to_string();
    }
    if spec.interpreter_path.trim().is_empty() && !spec.external_interpreter_path.trim().is_empty() {
        spec.interpreter_path = spec.external_interpreter_path.clone();
    }
    if spec.script_code.trim().is_empty()
        && spec.script_path.trim().is_empty()
        && !wf.step_pattern.trim().is_empty()
    {
        spec.script_path = wf.step_pattern.trim().to_string();
    }
    if spec.script_code.trim().is_empty() && spec.script_path.trim().is_empty() {
        return Err("external_script_empty".to_string());
    }

    let mut env = HashMap::new();
    env.insert("TOOLS3000_WORKFLOW_ID".to_string(), wf.id.clone());
    env.insert("TOOLS3000_WORKFLOW_NAME".to_string(), wf.name.clone());
    env.insert(
        "TOOLS3000_INPUT_SOURCE".to_string(),
        wf.input_source.clone(),
    );
    if !foreground_exe.trim().is_empty() {
        env.insert(
            "TOOLS3000_FG_PROCESS".to_string(),
            foreground_exe.trim().to_string(),
        );
    }
    // 兼容历史脚本读取 T3K_WORKFLOW_INPUT（截断至 8KB 防环境块超限，全量载荷经 stdin/TOOLS3000_INPUT_FILE 传递）
    env.insert(
        "T3K_WORKFLOW_INPUT".to_string(),
        truncate_utf8_bytes(input, MAX_ENV_CLIPBOARD_BYTES),
    );
    for (k, v) in vars {
        if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && v.len() <= 2048 {
            env.insert(format!("TOOLS3000_VAR_{}", k.to_ascii_uppercase()), v.clone());
        }
    }
    env.insert("PYTHONIOENCODING".to_string(), "utf-8".to_string());
    env.insert("PYTHONUTF8".to_string(), "1".to_string());

    let custom_path = effective_external_interpreter_path(&spec);
    let interp = normalize_external_interpreter(&spec.interpreter);
    let mut res = run_external_script_with_pipe(&spec, input, &env);
    if !res.success
        && custom_path.is_empty()
        && interp == "pwsh"
        && res.error.starts_with("interpreter_not_found")
    {
        spec.interpreter = "powershell".to_string();
        res = run_external_script_with_pipe(&spec, input, &env);
    }

    if res.success {
        Ok(res.stdout_utf8.trim_end_matches(['\r', '\n']).to_string())
    } else if !res.error.is_empty() {
        Err(res.error)
    } else if !res.stderr_utf8.trim().is_empty() {
        Err(res.stderr_utf8.trim().to_string())
    } else {
        Err(format!("external_script_failed_exit_{}", res.exit_code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_text_expander_script_env_caps_args_and_clipboard() {
        let rule = TextExpanderRule {
            id: "rule_demo".to_string(),
            ..TextExpanderRule::default()
        };
        let caps: Vec<String> = (1..=20).map(|i| format!("arg{i}")).collect();
        let big_clip = "a".repeat(MAX_ENV_CLIPBOARD_BYTES + 256);

        let env = build_text_expander_script_env(&rule, ";demo", &caps, &big_clip);
        assert_eq!(env.get("TOOLS3000_RULE_ID").map(String::as_str), Some("rule_demo"));
        assert_eq!(env.get("TOOLS3000_TRIGGER").map(String::as_str), Some(";demo"));
        assert_eq!(env.get("TOOLS3000_ARG_COUNT").map(String::as_str), Some("16"));
        assert_eq!(env.get("TOOLS3000_ARG16").map(String::as_str), Some("arg16"));
        assert!(!env.contains_key("TOOLS3000_ARG17"));
        assert_eq!(
            env.get("TOOLS3000_CLIPBOARD").map(String::len),
            Some(MAX_ENV_CLIPBOARD_BYTES)
        );
    }

    #[test]
    fn run_text_expander_external_script_rejects_empty_code() {
        let rule = TextExpanderRule::default();
        let res = run_text_expander_external_script(&rule, ";x", &[], "");
        assert!(!res.success);
        assert_eq!(res.error, "empty_external_script");
    }
}
