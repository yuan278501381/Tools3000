// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows_script.rs — 动作流开发者命名转换、内联 Lua 与外部脚本编辑器
//
// 职责：
//   1. 为动作流工作台提供 5 项命名转换步骤、内置 Lua 5.5 沙箱脚本编辑器（含 3 个一键范例模板）
//      与外部脚本解释器配置区（PowerShell 7 / Windows PowerShell / Node.js / Python / AutoHotkey / 自定义）。
//   2. 离线预览模式本地完整复现 5 项多行命名格式转换，联机模式直通 C++ workflow.dryRun。
//   3. 保持 workflows.rs 轻量清晰，不触碰 settings_view.rs 以外的冗余耦合。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::AnyElement;

use super::*;
use crate::ui_primitives::micro_tag;

/// 动作流脚本编辑器 UI 状态（由 SettingsAppView 持有）
#[derive(Clone, Debug)]
pub struct WorkflowScriptUiState {
    /// 外部脚本解释器选择: "auto" | "pwsh" | "powershell" | "node" | "python" | "ahk" | "custom"
    pub ext_interpreter: String,
    /// 外部脚本超时毫秒数 [500, 30000]
    pub ext_timeout_ms: i64,
    /// 后端探测到的本机解释器状态列表（来自 workflow.getAll -> detectedInterpreters）
    pub detected_interpreters: Vec<Value>,
    /// 超级面板内置项目录（来自 workflow.getAll -> superPanelBuiltins）
    pub super_panel_builtins: Vec<Value>,
    /// 超级面板已隐藏内置项 ID 集合（同步至 workflow.setSuperPanelBuiltins）
    pub super_panel_hidden_ids: HashSet<String>,
}

impl Default for WorkflowScriptUiState {
    fn default() -> Self {
        Self {
            ext_interpreter: "auto".to_string(),
            ext_timeout_ms: 5000,
            detected_interpreters: Vec::new(),
            super_panel_builtins: Vec::new(),
            super_panel_hidden_ids: HashSet::new(),
        }
    }
}

/// 3 个开箱即用内联 Lua 范例模板（纯英文代码注释确保全球 16 语种可读）
struct LuaSnippetTemplate {
    id: &'static str,
    label_fn: fn() -> String,
    code: &'static str,
}

fn lua_tpl_label_camel_to_snake() -> String {
    i18n::tr_zh_str("驼峰转下划线")
}

fn lua_tpl_label_json_kv() -> String {
    i18n::tr_zh_str("JSON 键值提取")
}

fn lua_tpl_label_md_list() -> String {
    i18n::tr_zh_str("Markdown 列表编号")
}

const LUA_INLINE_TEMPLATES: &[LuaSnippetTemplate] = &[
    LuaSnippetTemplate {
        id: "camel_to_snake",
        label_fn: lua_tpl_label_camel_to_snake,
        code: "-- Convert camelCase / PascalCase to snake_case per line\nlocal lines = {}\nfor line in (input .. \"\\n\"):gmatch(\"(.-)\\r?\\n\") do\n  local s = line:gsub(\"([A-Z]+)([A-Z][a-z])\", \"%1_%2\")\n  s = s:gsub(\"([a-z0-9])([A-Z])\", \"%1_%2\")\n  s = s:gsub(\"[%-%s]+\", \"_\"):lower()\n  table.insert(lines, s)\nend\nreturn table.concat(lines, \"\\n\")",
    },
    LuaSnippetTemplate {
        id: "json_kv_extract",
        label_fn: lua_tpl_label_json_kv,
        code: "-- Extract flat \"key\": value pairs from JSON text\nlocal out = {}\nfor k, v in input:gmatch('\"([^\"]+)\"%s*:%s*\"?([^\",}%]]+)\"?') do\n  local val = v:gsub(\"^%s+\", \"\"):gsub(\"%s+$\", \"\")\n  table.insert(out, k .. \" = \" .. val)\nend\nif #out == 0 then return input end\nreturn table.concat(out, \"\\n\")",
    },
    LuaSnippetTemplate {
        id: "md_numbered_list",
        label_fn: lua_tpl_label_md_list,
        code: "-- Number each non-empty line as a Markdown ordered list\nlocal out, n = {}, 0\nfor line in (input .. \"\\n\"):gmatch(\"(.-)\\r?\\n\") do\n  local trimmed = line:gsub(\"^%s+\", \"\"):gsub(\"%s+$\", \"\")\n  if trimmed ~= \"\" then\n    n = n + 1\n    trimmed = trimmed:gsub(\"^[%-%*%+]%s+\", \"\"):gsub(\"^%d+%.%s+\", \"\")\n    table.insert(out, tostring(n) .. \". \" .. trimmed)\n  else\n    table.insert(out, \"\")\n  end\nend\nreturn table.concat(out, \"\\n\")",
    },
];

/// 外部脚本 4 语言一键读取选中文本 (stdin -> stdout UTF-8) 标准范例模板
struct ExternalScriptStdinTemplate {
    id: &'static str,
    label: &'static str,
    interpreter: &'static str,
    code: &'static str,
}

const EXTERNAL_SCRIPT_STDIN_TEMPLATES: &[ExternalScriptStdinTemplate] = &[
    ExternalScriptStdinTemplate {
        id: "powershell",
        label: "PowerShell",
        interpreter: "pwsh",
        code: "# Read selected text from UTF-8 stdin and write result to stdout\n$utf8 = [System.Text.UTF8Encoding]::new($false)\n[Console]::InputEncoding = $utf8\n[Console]::OutputEncoding = $utf8\n$lines = [System.Collections.Generic.List[string]]::new()\nwhile ($null -ne ($line = [Console]::In.ReadLine())) {\n    $lines.Add($line)\n}\n$text = $lines -join \"`n\"\n# Replace with your own transformation:\n$result = $text.Trim()\n[Console]::Out.Write($result)",
    },
    ExternalScriptStdinTemplate {
        id: "python",
        label: "Python",
        interpreter: "python",
        code: "# Read selected text from UTF-8 stdin and write result to stdout\nimport sys\n\ntext = sys.stdin.read()\n# Replace with your own transformation:\nresult = text.strip()\nsys.stdout.write(result)",
    },
    ExternalScriptStdinTemplate {
        id: "node",
        label: "Node.js",
        interpreter: "node",
        code: "// Read selected text from UTF-8 stdin and write result to stdout\nconst fs = require('fs');\n\nconst text = fs.readFileSync(0, 'utf8');\n// Replace with your own transformation:\nconst result = text.trim();\nprocess.stdout.write(result);",
    },
    ExternalScriptStdinTemplate {
        id: "ahk",
        label: "AHK v2",
        interpreter: "ahk",
        code: "; Read selected text from UTF-8 stdin (with file fallback) and write result to stdout\n#Requires AutoHotkey v2.0\ntext := FileOpen(\"*\", \"r\", \"UTF-8\").Read()\nif (text = \"\" && EnvGet(\"TOOLS3000_INPUT_FILE\") != \"\")\n    text := FileRead(EnvGet(\"TOOLS3000_INPUT_FILE\"), \"UTF-8\")\n; Replace with your own transformation:\nresult := Trim(text)\nFileOpen(\"*\", \"w\", \"UTF-8\").Write(result)",
    },
];

/// 新增 7 项步骤名称解析（全部走 i18n::tr_zh_str 单一事实源）
pub(super) fn wf_script_token_label(tok: &str) -> Option<String> {
    match tok {
        "to_camel_case" => Some(i18n::tr_zh_str("转小驼峰 camelCase")),
        "to_snake_case" => Some(i18n::tr_zh_str("转下划线 snake_case")),
        "to_pascal_case" => Some(i18n::tr_zh_str("转大驼峰 PascalCase")),
        "to_kebab_case" => Some(i18n::tr_zh_str("转短横线 kebab-case")),
        "to_constant_case" => Some(i18n::tr_zh_str("转常量 CONSTANT_CASE")),
        "lua_inline" => Some(i18n::tr_zh_str("Lua 脚本")),
        "external_script" => Some(i18n::tr_zh_str("外部脚本")),
        _ => None,
    }
}

/// 全部 22 项动作流处理步骤选项列表（供步骤选择器芯片栏消费）
pub(super) fn wf_all_step_options() -> Vec<(&'static str, String)> {
    let keys: &[&'static str] = &[
        "clean_newlines",
        "trim_text",
        "normalize_spaces",
        "to_camel_case",
        "to_snake_case",
        "to_pascal_case",
        "to_kebab_case",
        "to_constant_case",
        "zh_convert",
        "zh_to_traditional",
        "zh_to_simplified",
        "translate",
        "ocr",
        "extract_urls",
        "to_uppercase",
        "to_lowercase",
        "url_encode",
        "url_decode",
        "base64_encode",
        "base64_decode",
        "lua_inline",
        "external_script",
    ];
    keys.iter()
        .map(|k| (*k, super::workflows::workflow_token_zh(k)))
        .collect()
}

/// 为命名转换 / 脚本步骤挑选最贴切的默认试跑样本
pub(super) fn wf_script_default_sample(steps: &[String]) -> Option<&'static str> {
    if steps.iter().any(|s| {
        matches!(
            s.as_str(),
            "to_camel_case"
                | "to_snake_case"
                | "to_pascal_case"
                | "to_kebab_case"
                | "to_constant_case"
        )
    }) {
        return Some("HTTPServerURL\\nmy_snake_case_var\\nkebab-case-item");
    }
    if steps.iter().any(|s| s == "lua_inline" || s == "external_script") {
        return Some("HTTPServerURL\\nTools3000 Workflow Script");
    }
    None
}

/// 脚本与解释器专属错误码友好文案映射
pub(super) fn wf_script_friendly_error(err: &str) -> Option<String> {
    let trimmed = err.trim();
    match trimmed {
        "lua_script_empty" => Some(i18n::tr_zh_str("请先填写 Lua 脚本代码后再试跑")),
        "lua_inline_timeout" => Some(i18n::tr_zh_str("Lua 脚本执行超时（已触发 5 秒沙箱保护中断）")),
        "external_script_empty" => Some(i18n::tr_zh_str("请先填写外部脚本路径或内联脚本代码")),
        "external_script_timeout" => Some(i18n::tr_zh_str("外部脚本执行超时，已强制终止子进程树")),
        "script_file_not_found" => Some(i18n::tr_zh_str("未找到指定的外部脚本文件，请检查路径")),
        "invalid_interpreter_path" => Some(i18n::tr_zh_str(
            "自定义解释器路径无效，请填写本地 .exe 可执行文件绝对路径",
        )),
        _ if trimmed.starts_with("interpreter_not_found:") => Some(i18n::tr_zh_str(
            "本机未检测到对应的脚本解释器，请先安装或指定自定义路径",
        )),
        _ => None,
    }
}

/// 离线预览时与 C++ 引擎 1:1 对齐的标识符切词算法（支持连续大写缩写与多行缩进保留）
fn split_identifier_words_offline(core: &str) -> Vec<String> {
    let chars: Vec<char> = core.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let is_word_char = |c: char| c.is_ascii_alphanumeric() || !c.is_ascii();

    for (i, &c) in chars.iter().enumerate() {
        if !is_word_char(c) {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(prev) = cur.chars().last() {
            let split_low_or_digit_to_upper =
                c.is_ascii_uppercase() && (prev.is_ascii_lowercase() || prev.is_ascii_digit());
            let split_acronym_end = c.is_ascii_uppercase()
                && prev.is_ascii_uppercase()
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if split_low_or_digit_to_upper || split_acronym_end {
                words.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn transform_lines_case_offline(input: &str, style: &str) -> String {
    let norm = input.replace("\r\n", "\n").replace('\r', "\n");
    norm.split('\n')
        .map(|line| {
            let lead_len = line
                .bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count();
            let trail_len = line
                .bytes()
                .rev()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count();
            if lead_len + trail_len >= line.len() {
                return line.to_string();
            }
            let lead = &line[..lead_len];
            let core = &line[lead_len..line.len() - trail_len];
            let trail = &line[line.len() - trail_len..];
            let words = split_identifier_words_offline(core);
            if words.is_empty() {
                return line.to_string();
            }
            let formatted = match style {
                "to_snake_case" => words
                    .iter()
                    .map(|w| w.to_ascii_lowercase())
                    .collect::<Vec<_>>()
                    .join("_"),
                "to_kebab_case" => words
                    .iter()
                    .map(|w| w.to_ascii_lowercase())
                    .collect::<Vec<_>>()
                    .join("-"),
                "to_constant_case" => words
                    .iter()
                    .map(|w| w.to_ascii_uppercase())
                    .collect::<Vec<_>>()
                    .join("_"),
                "to_pascal_case" => words
                    .iter()
                    .map(|w| {
                        let mut low = w.to_ascii_lowercase();
                        if let Some(first) = low.get_mut(0..1) {
                            first.make_ascii_uppercase();
                        }
                        low
                    })
                    .collect::<String>(),
                _ => words
                    .iter()
                    .enumerate()
                    .map(|(idx, w)| {
                        let mut low = w.to_ascii_lowercase();
                        if idx > 0 {
                            if let Some(first) = low.get_mut(0..1) {
                                first.make_ascii_uppercase();
                            }
                        }
                        low
                    })
                    .collect::<String>(),
            };
            format!("{lead}{formatted}{trail}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 离线预览时处理新增 7 项步骤（5 项命名转换本地即时执行，Lua/外部脚本提示需联机运行）
pub(super) fn wf_offline_script_or_case_step(
    step: &str,
    input: &str,
) -> Option<Result<String, String>> {
    match step {
        "to_camel_case"
        | "to_snake_case"
        | "to_pascal_case"
        | "to_kebab_case"
        | "to_constant_case" => Some(Ok(transform_lines_case_offline(input, step))),
        "lua_inline" | "external_script" => Some(Err(i18n::tr_zh_str(
            "脚本步骤需从 Tools3000.exe 联机试跑",
        ))),
        _ => None,
    }
}

fn normalize_ext_interpreter_ui(raw: &str) -> String {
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

impl SettingsAppView {
    /// 载入或重置动作流脚本草稿（新建 / 编辑 / 复制改写共用）
    pub(super) fn load_workflow_script_draft(
        &mut self,
        wf: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lua_code = wf
            .and_then(|v| v.get("luaScript"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ext_obj = wf.and_then(|v| v.get("externalScript"));
        let interp = ext_obj
            .and_then(|e| e.get("interpreter"))
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let interp_path = wf
            .and_then(|v| v.get("externalInterpreterPath"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                ext_obj
                    .and_then(|e| e.get("interpreterPath"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
            .to_string();
        let script_path = ext_obj
            .and_then(|e| e.get("scriptPath"))
            .and_then(Value::as_str)
            .or_else(|| wf.and_then(|v| v.get("externalScriptPath")).and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let script_code = ext_obj
            .and_then(|e| e.get("scriptCode"))
            .and_then(Value::as_str)
            .or_else(|| wf.and_then(|v| v.get("externalScriptBody")).and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let args = ext_obj
            .and_then(|e| e.get("args"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let timeout_ms = ext_obj
            .and_then(|e| e.get("timeoutMs"))
            .and_then(Value::as_i64)
            .or_else(|| wf.and_then(|v| v.get("externalTimeoutMs")).and_then(Value::as_i64))
            .unwrap_or(5000)
            .clamp(500, 30000);

        self.workflow_script_ui.ext_interpreter = normalize_ext_interpreter_ui(interp);
        self.workflow_script_ui.ext_timeout_ms = timeout_ms;
        self.ui_flags.insert("wf_script_dry_run_loading".into(), false);
        self.ui_values.remove("wf_script_dry_run_result");

        let lua_area = self.get_or_create_textarea(
            "wf-lua-script",
            &i18n::tr_zh_str("编写 Lua 脚本（可用变量 input 与 ctx，使用 return 返回处理结果）"),
            5,
            12,
            window,
            cx,
        );
        lua_area.update(cx, |s, cx| s.set_value(lua_code, window, cx));

        let ext_interp_inp = self.get_or_create_input(
            "wf-ext-interp-path",
            &i18n::tr_zh_str(
                "留空则自动使用系统环境变量 PATH 中的解释器，例如 C:\\Python312\\python.exe",
            ),
            window,
            cx,
        );
        ext_interp_inp.update(cx, |s, cx| s.set_value(interp_path, window, cx));

        let test_sample_inp = self.get_or_create_input(
            "wf-script-test-sample",
            &i18n::tr_zh_str("输入试跑样例文本（支持 \\n 换行）..."),
            window,
            cx,
        );
        test_sample_inp.update(cx, |s, cx| {
            s.set_value("HTTPServerURL\\nTools3000 Workflow Script".to_string(), window, cx)
        });

        let ext_path_inp = self.get_or_create_input(
            "wf-ext-script-path",
            &i18n::tr_zh_str("外部脚本文件路径（可选，如 D:\\scripts\\format.ps1）"),
            window,
            cx,
        );
        ext_path_inp.update(cx, |s, cx| s.set_value(script_path, window, cx));

        let ext_args_inp = self.get_or_create_input(
            "wf-ext-script-args",
            &i18n::tr_zh_str("附加命令行参数（可选）"),
            window,
            cx,
        );
        ext_args_inp.update(cx, |s, cx| s.set_value(args, window, cx));

        let ext_code_area = self.get_or_create_textarea(
            "wf-ext-script-code",
            &i18n::tr_zh_str("内联外部脚本代码（可选，运行时写入临时文件执行并在退出后自动清理）"),
            4,
            10,
            window,
            cx,
        );
        ext_code_area.update(cx, |s, cx| s.set_value(script_code, window, cx));
    }

    /// 采集当前表单中的内联 Lua 代码与外部脚本规范 JSON（供 workflow.save 持久化）
    pub(super) fn collect_workflow_script_payload(&self, cx: &Context<Self>) -> (String, Value) {
        let lua_script = self
            .inputs.textarea_inputs
            .get("wf-lua-script")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let interp_path = self
            .inputs.text_inputs
            .get("wf-ext-interp-path")
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let script_path = self
            .inputs.text_inputs
            .get("wf-ext-script-path")
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let args = self
            .inputs.text_inputs
            .get("wf-ext-script-args")
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let script_code = self
            .inputs.textarea_inputs
            .get("wf-ext-script-code")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let interp = normalize_ext_interpreter_ui(&self.workflow_script_ui.ext_interpreter);
        let timeout_ms = self.workflow_script_ui.ext_timeout_ms.clamp(500, 30000);

        (
            lua_script,
            json!({
                "interpreter": interp,
                "interpreterPath": interp_path,
                "scriptPath": script_path,
                "scriptCode": script_code,
                "args": args,
                "timeoutMs": timeout_ms,
            }),
        )
    }

    /// 发起编辑器内联草稿脚本一键试跑（直通后端 `workflow.dryRun` 草稿参数契约）
    fn trigger_workflow_script_draft_test(&mut self, cx: &mut Context<Self>) {
        let raw_sample = self
            .inputs.text_inputs
            .get("wf-script-test-sample")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let expanded = super::workflows::wf_expand_sample_escapes(&raw_sample);
        if expanded.trim().is_empty() {
            self.ui_flags.insert("wf_script_dry_run_loading".into(), false);
            self.ui_values.insert(
                "wf_script_dry_run_result".into(),
                json!({
                    "success": false,
                    "output": "",
                    "error": "empty_input",
                }),
            );
            cx.notify();
            return;
        }
        let steps = self.read_workflow_draft_steps();
        let (lua_script, ext_script) = self.collect_workflow_script_payload(cx);
        let ext_interp = ext_script
            .get("interpreter")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let ext_interp_path = ext_script
            .get("interpreterPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ext_script_path = ext_script
            .get("scriptPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ext_script_body = ext_script
            .get("scriptCode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ext_timeout_ms = ext_script
            .get("timeoutMs")
            .and_then(Value::as_i64)
            .unwrap_or(5000);

        if is_ipc_connected() {
            self.ui_flags.insert("wf_script_dry_run_loading".into(), true);
            self.fetch_rpc_into(
                "_wf_script_dry_run",
                "workflow.dryRun",
                json!({
                    "steps": steps,
                    "luaScript": lua_script,
                    "externalInterpreter": ext_interp,
                    "externalInterpreterPath": ext_interp_path,
                    "externalScriptPath": ext_script_path,
                    "externalScriptBody": ext_script_body,
                    "externalTimeoutMs": ext_timeout_ms,
                    "externalScript": ext_script,
                    "sampleInput": expanded,
                    "sampleText": expanded,
                }),
                cx,
            );
        } else {
            self.ui_flags.insert("wf_script_dry_run_loading".into(), false);
            self.ui_values.insert(
                "wf_script_dry_run_result".into(),
                json!({
                    "success": false,
                    "output": "",
                    "error": i18n::tr_zh_str("脚本步骤需从 Tools3000.exe 联机试跑"),
                }),
            );
        }
        cx.notify();
    }

    /// 渲染脚本编辑器底部紧凑「样例输入 + 测试脚本」条与内联试跑结果面板
    fn render_script_inline_test_panel(
        &self,
        slot_prefix: &'static str,
        sample_inp: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let loading = self
            .ui_flags
            .get("wf_script_dry_run_loading")
            .copied()
            .unwrap_or(false);
        let result = self.ui_values.get("wf_script_dry_run_result").cloned();

        v_flex()
            .w_full()
            .min_w_0()
            .pt(px(6.0))
            .border_t_1()
            .border_color(pal.border_hairline)
            .gap(px(7.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t3k_input(sample_inp, BTN_H_COMPACT).cleanable(true)),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("wf-{slot_prefix}-test-btn")),
                            if loading {
                                i18n::tr_zh_str("测试中...")
                            } else {
                                i18n::tr_zh_str("测试脚本")
                            },
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .disabled(loading)
                        .icon(t3k_btn_icon(if loading { "loader-circle" } else { "play" }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_workflow_script_draft_test(cx);
                        })),
                    ),
            )
            .when_some(result, |box_c, res| {
                let ok = res.get("success").and_then(Value::as_bool).unwrap_or(false);
                let output = res
                    .get("output")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let err_raw = res
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let stderr_text = res
                    .get("stderr")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                let exit_code = res.get("exitCode").and_then(Value::as_i64);
                let elapsed_ms = res.get("elapsedMs").and_then(Value::as_u64);
                let out_copy = output.clone();

                box_c.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(9.0))
                        .rounded(px(6.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(if ok { pal.accent_border } else { pal.danger })
                        .gap(px(6.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            lucide_svg(
                                                if ok { "check-circle-2" } else { "circle-alert" },
                                                13.5,
                                            )
                                            .text_color(if ok { pal.success } else { pal.danger }),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if ok {
                                                    pal.text_primary
                                                } else {
                                                    pal.danger
                                                })
                                                .child(if ok {
                                                    i18n::tr_zh("脚本试跑成功")
                                                } else {
                                                    i18n::tr_zh("脚本试跑失败")
                                                }),
                                        )
                                        .when_some(elapsed_ms, |row, ms| {
                                            row.child(micro_tag(format!("{ms} ms"), false, pal))
                                        })
                                        .when_some(
                                            exit_code.filter(|&c| !ok || c != 0),
                                            |row, code| {
                                                let cs = code.to_string();
                                                row.child(micro_tag(
                                                    i18n::tr_zh_fmt_str(
                                                        "退出码 {{code}}",
                                                        &[("code", cs.as_str())],
                                                    ),
                                                    false,
                                                    pal,
                                                ))
                                            },
                                        ),
                                )
                                .when(ok && !output.is_empty(), |hdr| {
                                    hdr.child(
                                        std_button(
                                            SharedString::from(format!("wf-{slot_prefix}-copy-out")),
                                            i18n::tr_zh_str("复制输出"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("copy"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                                out_copy.clone(),
                                            ));
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("已复制脚本试跑输出"),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                    )
                                }),
                        )
                        .when(ok, |panel| {
                            panel.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(5.0))
                                    .bg(pal.surface_elevated)
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(if output.is_empty() {
                                        i18n::tr_zh_str("（空输出）")
                                    } else {
                                        output
                                    }),
                            )
                        })
                        .when(!ok, |panel| {
                            let friendly = if err_raw.is_empty() {
                                i18n::tr_zh_str("脚本执行失败，请检查脚本语法与解释器配置")
                            } else {
                                super::workflows::wf_friendly_dry_run_error(&err_raw)
                            };
                            panel
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.danger)
                                        .child(friendly),
                                )
                                .when(!stderr_text.is_empty(), |p| {
                                    p.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(5.0))
                                            .bg(pal.surface_elevated)
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(stderr_text),
                                    )
                                })
                        }),
                )
            })
    }

    /// 按需展开内联 Lua 脚本编辑器与外部脚本解释器配置区
    pub(super) fn render_workflow_script_editors(
        &mut self,
        draft_steps: &[String],
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let has_lua = draft_steps.iter().any(|s| s == "lua_inline");
        let has_ext = draft_steps.iter().any(|s| s == "external_script");
        if !has_lua && !has_ext {
            return None;
        }

        let test_sample_inp = self.get_or_create_input(
            "wf-script-test-sample",
            &i18n::tr_zh_str("输入试跑样例文本（支持 \\n 换行）..."),
            window,
            cx,
        );

        let lua_area = if has_lua {
            Some(self.get_or_create_textarea(
                "wf-lua-script",
                &i18n::tr_zh_str("编写 Lua 脚本（可用变量 input 与 ctx，使用 return 返回处理结果）"),
                5,
                12,
                window,
                cx,
            ))
        } else {
            None
        };

        let ext_controls = if has_ext {
            let interp_inp = self.get_or_create_input(
                "wf-ext-interp-path",
                &i18n::tr_zh_str(
                    "留空则自动使用系统环境变量 PATH 中的解释器，例如 C:\\Python312\\python.exe",
                ),
                window,
                cx,
            );
            let path_inp = self.get_or_create_input(
                "wf-ext-script-path",
                &i18n::tr_zh_str("外部脚本文件路径（可选，如 D:\\scripts\\format.ps1）"),
                window,
                cx,
            );
            let args_inp = self.get_or_create_input(
                "wf-ext-script-args",
                &i18n::tr_zh_str("附加命令行参数（可选）"),
                window,
                cx,
            );
            let code_area = self.get_or_create_textarea(
                "wf-ext-script-code",
                &i18n::tr_zh_str("内联外部脚本代码（可选，运行时写入临时文件执行并在退出后自动清理）"),
                4,
                10,
                window,
                cx,
            );
            Some((interp_inp, path_inp, args_inp, code_area))
        } else {
            None
        };

        let detected_map: HashMap<String, (bool, String)> = self
            .workflow_script_ui
            .detected_interpreters
            .iter()
            .filter_map(|item| {
                let id = item.get("id").and_then(Value::as_str)?.to_string();
                let avail = item.get("available").and_then(Value::as_bool).unwrap_or(false);
                let path = item.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                Some((id, (avail, path)))
            })
            .collect();

        let cur_interp = normalize_ext_interpreter_ui(&self.workflow_script_ui.ext_interpreter);
        let cur_timeout = self.workflow_script_ui.ext_timeout_ms.clamp(500, 30000);

        let mut container = v_flex().w_full().min_w_0().gap(px(10.0));

        // 1. 内联 Lua 5.5 脚本编辑器卡片
        if let Some(lua_ent) = lua_area {
            let lua_for_tpl = lua_ent.clone();
            container = container.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(12.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.accent_border)
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("code", 14.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("内联 Lua 脚本编辑器")),
                                    )
                                    .child(micro_tag(
                                        i18n::tr_zh_str("内置 Lua 5.5 · 5秒超时沙箱"),
                                        true,
                                        pal,
                                    )),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("范例模板：")),
                                    )
                                    .children(LUA_INLINE_TEMPLATES.iter().map(|tpl| {
                                        let ent = lua_for_tpl.clone();
                                        let code = tpl.code;
                                        let name = (tpl.label_fn)();
                                        std_button(
                                            SharedString::from(format!("wf-lua-tpl-{}", tpl.id)),
                                            name.clone(),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("sparkles"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            ent.update(cx, |s, cx| s.set_value(code.to_string(), window, cx));
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("已填入 Lua 脚本范例模板"),
                                                false,
                                            ));
                                            cx.notify();
                                        }))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .font_family(cached_mono_font_family())
                            .child(t3k_textarea(&lua_ent)),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str(
                                "注入变量：input（当前输入文本）、ctx.workflowId / ctx.inputSource；直接 return 返回转换结果。",
                            )),
                    )
                    .child(self.render_script_inline_test_panel("lua", &test_sample_inp, pal, cx)),
            );
        }

        // 2. 外部脚本解释器配置卡片（0 体积复用本机解释器 + UTF-8 管道）
        if let Some((interp_inp, path_inp, args_inp, code_area)) = ext_controls {
            let interp_choices: [(&'static str, String, bool); 7] = [
                ("auto", i18n::tr_zh_str("自动识别"), false),
                ("pwsh", "PowerShell 7".to_string(), true),
                ("powershell", "Windows PowerShell".to_string(), true),
                ("node", "Node.js".to_string(), true),
                ("python", "Python".to_string(), true),
                ("ahk", "AutoHotkey".to_string(), true),
                ("custom", i18n::tr_zh_str("自定义解释器"), false),
            ];
            let timeout_presets: [(i64, String); 4] = [
                (2000, i18n::tr_zh_str("2 秒")),
                (5000, i18n::tr_zh_str("5 秒")),
                (10000, i18n::tr_zh_str("10 秒")),
                (30000, i18n::tr_zh_str("30 秒")),
            ];

            container = container.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(12.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.accent_border)
                    .gap(px(9.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("terminal", 14.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("外部脚本配置（UTF-8 静默管道）")),
                                    )
                                    .child(micro_tag(
                                        i18n::tr_zh_str("按需复用本机解释器 · 0 体积打包"),
                                        false,
                                        pal,
                                    )),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("clock", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("超时上限：")),
                                    )
                                    .child(segmented_track(pal).children(timeout_presets.iter().map(
                                        |(ms, lbl)| {
                                            let ms_v = *ms;
                                            segmented_item(
                                                SharedString::from(format!("wf-ext-to-{ms_v}")),
                                                lbl.clone(),
                                                cur_timeout == ms_v,
                                                22.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.workflow_script_ui.ext_timeout_ms = ms_v;
                                                cx.notify();
                                            }))
                                        },
                                    ))),
                            ),
                    )
                    // 本机解释器选择胶囊（绿点表示本机已检测到，灰点表示未安装）
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .children(interp_choices.iter().map(|(iid, lbl, probeable)| {
                                let iid_s = (*iid).to_string();
                                let active = cur_interp == *iid;
                                let probe_state = detected_map.get(*iid);
                                let is_avail = probe_state.map(|(ok, _)| *ok).unwrap_or(false);
                                let tip_text = if *probeable {
                                    match probe_state {
                                        Some((true, p)) if !p.is_empty() => format!("{lbl}: {p}"),
                                        _ => format!("{lbl}: {}", i18n::tr_zh_str("本机未检测到")),
                                    }
                                } else {
                                    lbl.clone()
                                };
                                let dot_color = if is_avail { pal.success } else { pal.text_muted };
                                h_dir()
                                    .id(SharedString::from(format!("wf-ext-interp-{iid}")))
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(5.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active { pal.surface_bg } else { pal.control_track })
                                    .border_1()
                                    .border_color(if active { pal.accent_border } else { pal.border_hairline })
                                    .tooltip(move |w, cx| Tooltip::new(tip_text.clone()).build(w, cx))
                                    .when(*probeable, |chip| {
                                        chip.child(
                                            div()
                                                .size(px(6.5))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(dot_color),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(lbl.clone()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.workflow_script_ui.ext_interpreter = iid_s.clone();
                                        cx.notify();
                                    }))
                            })),
                    )
                    // 自定义解释器路径（始终可见且可选；留空自动回退系统 PATH 探测）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("自定义解释器路径")),
                            )
                            .child(div().w_full().min_w_0().child(t3k_input(&interp_inp, BTN_H_STANDARD).cleanable(true))),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(8.0))
                            .child(div().flex_1().min_w_0().child(t3k_input(&path_inp, BTN_H_STANDARD).cleanable(true)))
                            .child(div().flex_1().min_w_0().child(t3k_input(&args_inp, BTN_H_STANDARD).cleanable(true))),
                    )
                    // 外部脚本 4 语言一键插入 stdin 读取示例模板微胶囊按钮组
                    .child({
                        let code_for_tpl = code_area.clone();
                        let pwsh_available = detected_map
                            .get("pwsh")
                            .map(|(ok, _)| *ok)
                            .unwrap_or(false);
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or_str(
                                        "",
                                        "一键插入读取选中文本示例：",
                                        "Insert stdin template:",
                                    )),
                            )
                            .children(EXTERNAL_SCRIPT_STDIN_TEMPLATES.iter().map(|tpl| {
                                let ent = code_for_tpl.clone();
                                let code = tpl.code;
                                let target_interp = if tpl.id == "powershell" && !pwsh_available {
                                    "powershell"
                                } else {
                                    tpl.interpreter
                                };
                                std_button(
                                    SharedString::from(format!("wf-ext-tpl-{}", tpl.id)),
                                    tpl.label,
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("sparkles"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    ent.update(cx, |s, cx| {
                                        s.set_value(code.to_string(), window, cx)
                                    });
                                    this.workflow_script_ui.ext_interpreter =
                                        target_interp.to_string();
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "已填入外部脚本读取选中文本示例并切换解释器",
                                            "Inserted external script stdin template & switched interpreter",
                                        ),
                                        false,
                                    ));
                                    cx.notify();
                                }))
                            }))
                    })
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .font_family(cached_mono_font_family())
                            .child(t3k_textarea(&code_area)),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str(
                                "静默无黑框通过 UTF-8 stdin 传入文本并读取 stdout；同时注入 TOOLS3000_INPUT_FILE / TOOLS3000_OUTPUT_FILE 供 AutoHotkey 等脚本读写。",
                            )),
                    )
                    .child(self.render_script_inline_test_panel("ext", &test_sample_inp, pal, cx)),
            );
        }

        Some(container.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue404_external_script_stdin_templates_cover_four_languages() {
        assert_eq!(EXTERNAL_SCRIPT_STDIN_TEMPLATES.len(), 4);
        let by_id = |id: &str| {
            EXTERNAL_SCRIPT_STDIN_TEMPLATES
                .iter()
                .find(|t| t.id == id)
                .unwrap_or_else(|| panic!("missing template {id}"))
        };

        let ps = by_id("powershell");
        assert!(ps.code.contains("[Console]::InputEncoding"));
        assert!(ps.code.contains("[Console]::OutputEncoding"));
        assert!(ps.code.contains("ReadLine()"));

        let py = by_id("python");
        assert_eq!(py.interpreter, "python");
        assert!(py.code.contains("sys.stdin.read()"));

        let node = by_id("node");
        assert_eq!(node.interpreter, "node");
        assert!(node.code.contains("fs.readFileSync(0, 'utf8')"));

        let ahk = by_id("ahk");
        assert_eq!(ahk.interpreter, "ahk");
        assert!(ahk.code.contains("FileOpen(\"*\", \"r\""));
    }
}
