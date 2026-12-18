// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows.rs — 动作流与超级面板工作台 (workflows)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 动作流专属带参数双语插值辅助（严格使用 `workflows.*` 键并在 RTL 下自动 LRI..PDI 隔离）
fn wf_tf(key: &str, zh: &str, en: &str, args: &[(&str, &str)]) -> String {
    let tmpl = i18n::t_or_str(key, zh, en);
    tools3000_settings_model::i18n::format_interpolated(&tmpl, args, is_rtl())
}

/// 识别绑定至独立全局热键的内置预设 ID（单源对齐全局热键一览，避免双份漂移）
fn wf_linked_global_hotkey(id: &str) -> Option<&'static str> {
    match id {
        "preset.translate_replace" | "preset.translate_inplace" => Some("Translate In-Place"),
        "preset.zh_convert_replace" => Some("Convert Chinese Script"),
        _ => None,
    }
}

/// 将动作流图标名安全规范化为 assets_icons.rs 真实内置官方 Lucide SVG 名称
fn wf_safe_icon_name(raw: &str) -> &'static str {
    match raw.trim() {
        "languages" | "globe" => "globe",
        "sparkles" => "sparkles",
        "scan" | "scan-text" => "scan-text",
        "camera" => "camera",
        "check-square" | "square-check" => "square-check",
        "clipboard-list" => "clipboard-list",
        "file-text" => "file-text",
        "folder" => "folder",
        "code" => "code",
        "link" => "link",
        "search" => "search",
        "pin" => "pin",
        "type" => "type",
        _ => "zap",
    }
}

/// 动作流内置预设双语标题与人话描述映射（自定义动作流原样保留用户文案）
fn wf_localized_preset_meta(id: &str, raw_name: &str, raw_desc: &str) -> (String, String) {
    match id {
        "preset.translate_replace" | "preset.translate_inplace" => (
            i18n::t_or_str(
                "workflows.preset_translate_name",
                "无弹窗原位翻译替换",
                "In-Place Translate & Replace",
            ),
            i18n::t_or_str(
                "workflows.preset_translate_desc",
                "选中文本智能双语互译并直接替换原词（只读界面自动弹出轻量译文卡）",
                "Translate selected text and replace it silently in place (falls back to a light popup on read-only views)",
            ),
        ),
        "preset.zh_convert_replace" => (
            i18n::t_or_str("workflows.preset_zh_convert_name", "离线简繁互转替换", "Offline Simp/Trad Convert"),
            i18n::t_or_str("workflows.preset_zh_convert_desc", "基于内置 OpenCC 词库 0ms 离线识别并原位互转简繁体（只读界面自动弹出预览）", "Convert selected Chinese text between Simplified and Traditional offline via OpenCC"),
        ),
        "preset.clean_copy" => (
            i18n::t_or_str(
                "workflows.preset_clean_copy_name",
                "去除换行并净化复制",
                "Clean Line Breaks & Copy",
            ),
            i18n::t_or_str(
                "workflows.preset_clean_copy_desc",
                "自动合并 PDF 或网页复制带来的乱换行与多余空格，一键复制干净段落",
                "Join broken PDF/web line wraps and extra spaces into clean paragraphs on your clipboard",
            ),
        ),
        "preset.capture_ocr_copy" => (
            i18n::t_or_str(
                "workflows.preset_ocr_copy_name",
                "框选一步识字并复制",
                "Region OCR & Copy",
            ),
            i18n::t_or_str(
                "workflows.preset_ocr_copy_desc",
                "框选屏幕任意区域，离线高精度提取文字并直接写入剪贴板",
                "Drag over any screen region to extract text offline and copy it directly",
            ),
        ),
        "preset.capture_translate" => (
            i18n::t_or_str(
                "workflows.preset_ocr_translate_name",
                "框选一步原位译图",
                "Region OCR & Translate",
            ),
            i18n::t_or_str(
                "workflows.preset_ocr_translate_desc",
                "框选屏幕外语区域，离线识字并即刻展示双语译文",
                "Drag over foreign screen text for offline OCR and instant translation",
            ),
        ),
        "preset.send_to_todo" => (
            i18n::t_or_str(
                "workflows.preset_todo_name",
                "选中内容一键转待办",
                "Send Selection to To Do",
            ),
            i18n::t_or_str(
                "workflows.preset_todo_desc",
                "把当前选中的文字或文件直接加入 Tools3000 待办「我的一天」",
                "Add selected text or files straight into Tools3000 To Do (My Day)",
            ),
        ),
        _ => (raw_name.to_string(), raw_desc.to_string()),
    }
}

/// 由 sceneTag / inputSource 派生人话场景小胶囊（矢量图标 + 通俗中文/英文标签）
fn wf_scene_tag_meta(scene_tag: &str) -> (&'static str, String) {
    match scene_tag {
        "selected_text" => (
            "type",
            i18n::t_or_str("workflows.scene_selected_text", "选中文字时显示", "On Selected Text"),
        ),
        "selected_files" => (
            "folder",
            i18n::t_or_str("workflows.scene_selected_files", "选中文件时显示", "On Selected Files"),
        ),
        "region_capture" => (
            "scan-text",
            i18n::t_or_str("workflows.scene_region_capture", "框选屏幕触发", "Region Capture"),
        ),
        "clipboard" => (
            "clipboard-list",
            i18n::t_or_str("workflows.scene_clipboard", "读取剪贴板", "From Clipboard"),
        ),
        _ => (
            "sparkles",
            i18n::t_or_str("workflows.scene_smart_auto", "智能识别场景", "Smart Context"),
        ),
    }
}

/// 为不同文本动作流生成最贴切的逼真默认试跑样本（支持 `\n` 转义直观展示与编辑）
fn wf_default_sample_for_steps(steps: &[String]) -> &'static str {
    if steps.iter().any(|s| s == "extract_urls") {
        "Release notes: https://github.com/yuan278501381/tools3000 and docs https://tools3000.dev/guide"
    } else if steps.iter().any(|s| s == "base64_decode") {
        "VG9vbHMzMDAwOiBGYXN0LCBOYXRpdmUsIEVsZWdhbnQh"
    } else if steps.iter().any(|s| s == "url_decode") {
        "https://example.com/search?q=Tools3000%20%E5%8A%A8%E4%BD%9C%E6%B5%81&lang=zh-CN"
    } else {
        "Modern desktop work-\\nflows   demand instant,\\nzero-friction text\\nprocessing.\\n\\n支持 PDF 断行合并与\\n一键翻译处理。"
    }
}

/// 将单行输入框中直观输入的 `\n` / `\t` 转义展开为真实换行与制表符，便于试跑多行 PDF 样本
fn wf_expand_sample_escapes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 动作流沙盒试跑错误码的人话友好映射
fn wf_friendly_dry_run_error(err: &str) -> String {
    match err.trim() {
        "no_urls_found" => i18n::t_or_str(
            "workflows.sandbox_err_no_urls",
            "示例文本中未检测到可提取的网页链接",
            "No URLs detected in the sample text",
        ),
        "invalid_base64" => i18n::t_or_str(
            "workflows.sandbox_err_invalid_base64",
            "示例文本不是有效的 Base64 编码",
            "Sample text is not valid Base64",
        ),
        "empty_input" => i18n::t_or_str(
            "workflows.sandbox_err_empty",
            "请先输入示例文本后再试跑",
            "Enter sample text before running",
        ),
        other => crate::ipc_errors::friendly_backend_error(other),
    }
}

/// 独立离线预览模式下的纯文本步骤轻量试跑回退（联机时 100% 走真实 C++ `workflow.dryRun`）
fn wf_offline_dry_run_preview(steps: &[String], input: &str) -> Result<String, String> {
    let mut cur = input.to_string();
    for step in steps {
        match step.as_str() {
            "trim_text" => cur = cur.trim().to_string(),
            "clean_newlines" => {
                let norm = cur.replace("\r\n", "\n").replace('\r', "\n");
                let bytes = norm.as_bytes();
                let mut out = String::with_capacity(norm.len());
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'\n' {
                        let mut nl = 0;
                        while i < bytes.len() && bytes[i] == b'\n' {
                            nl += 1;
                            i += 1;
                        }
                        if nl >= 2 {
                            out.push_str("\n\n");
                        } else if out.ends_with('-') {
                            out.pop();
                        } else if let (Some(prev), Some(&next)) = (out.as_bytes().last().copied(), bytes.get(i)) {
                            if prev < 0x80
                                && next < 0x80
                                && !prev.is_ascii_whitespace()
                                && !next.is_ascii_whitespace()
                            {
                                out.push(' ');
                            }
                        }
                    } else {
                        let ch = norm[i..].chars().next().unwrap_or(' ');
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
                cur = out;
            }
            "normalize_spaces" => {
                let mut out = String::with_capacity(cur.len());
                let mut prev_sp = false;
                for ch in cur.chars() {
                    if ch == ' ' || ch == '\t' {
                        if !prev_sp {
                            out.push(' ');
                            prev_sp = true;
                        }
                    } else {
                        out.push(ch);
                        prev_sp = false;
                    }
                }
                cur = out;
            }
            "to_uppercase" => cur = cur.to_ascii_uppercase(),
            "to_lowercase" => cur = cur.to_ascii_lowercase(),
            "extract_urls" => {
                let urls: Vec<&str> = cur
                    .split_whitespace()
                    .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
                    .map(|w| w.trim_end_matches(&['.', ',', ';', ')', ']'][..]))
                    .collect();
                if urls.is_empty() {
                    return Err("no_urls_found".to_string());
                }
                cur = urls.join("\n");
            }
            "translate" => {
                return Err(i18n::t_or_str(
                    "workflows.sandbox_offline_translate_hint",
                    "翻译步骤需从 Tools3000.exe 联机运行",
                    "Translation steps require running inside Tools3000.exe",
                ));
            }
            _ => {}
        }
    }
    Ok(cur)
}

/// 动作流内置 5 条预设兜底（严格对齐 C++ ActionPipelineEngine::getBuiltinPresets()）
fn fallback_builtin_workflows() -> Vec<Value> {
    vec![
        json!({
            "id": "preset.translate_replace",
            "name": i18n::t_or_str("workflows.preset_translate_name", "无弹窗原位翻译替换", "In-Place Translate & Replace"),
            "description": i18n::t_or_str("workflows.preset_translate_desc", "选中文本智能双语互译并直接替换原词（只读界面自动弹出轻量译文卡）", "Translate selected text and replace it silently in place (falls back to a light popup on read-only views)"),
            "icon": "languages",
            "enabled": true,
            "builtinPreset": true,
            "input": "selected_text",
            "sceneTag": "selected_text",
            "steps": ["trim_text", "translate"],
            "output": "replace_inplace",
            "hotkey": "Alt+Shift+X"
        }),
        json!({
            "id": "preset.clean_copy",
            "name": i18n::t_or_str("workflows.preset_clean_copy_name", "去除换行并净化复制", "Clean Line Breaks & Copy"),
            "description": i18n::t_or_str("workflows.preset_clean_copy_desc", "自动合并 PDF 或网页复制带来的乱换行与多余空格，一键复制干净段落", "Join broken PDF/web line wraps and extra spaces into clean paragraphs on your clipboard"),
            "icon": "sparkles",
            "enabled": true,
            "builtinPreset": true,
            "input": "selected_text",
            "sceneTag": "selected_text",
            "steps": ["clean_newlines", "normalize_spaces", "trim_text"],
            "output": "copy_clipboard",
            "hotkey": ""
        }),
        json!({
            "id": "preset.capture_ocr_copy",
            "name": i18n::t_or_str("workflows.preset_ocr_copy_name", "框选一步识字并复制", "Region OCR & Copy"),
            "description": i18n::t_or_str("workflows.preset_ocr_copy_desc", "框选屏幕任意区域，离线高精度提取文字并直接写入剪贴板", "Drag over any screen region to extract text offline and copy it directly"),
            "icon": "scan-text",
            "enabled": true,
            "builtinPreset": true,
            "input": "region_capture",
            "sceneTag": "region_capture",
            "steps": ["ocr"],
            "output": "copy_clipboard",
            "hotkey": ""
        }),
        json!({
            "id": "preset.capture_translate",
            "name": i18n::t_or_str("workflows.preset_ocr_translate_name", "框选一步原位译图", "Region OCR & Translate"),
            "description": i18n::t_or_str("workflows.preset_ocr_translate_desc", "框选屏幕外语区域，离线识字并即刻展示双语译文", "Drag over foreign screen text for offline OCR and instant translation"),
            "icon": "camera",
            "enabled": true,
            "builtinPreset": true,
            "input": "region_capture",
            "sceneTag": "region_capture",
            "steps": ["ocr", "translate"],
            "output": "popup_translate",
            "hotkey": ""
        }),
        json!({
            "id": "preset.send_to_todo",
            "name": i18n::t_or_str("workflows.preset_todo_name", "选中内容一键转待办", "Send Selection to To Do"),
            "description": i18n::t_or_str("workflows.preset_todo_desc", "把当前选中的文字或文件直接加入 Tools3000 待办「我的一天」", "Add selected text or files straight into Tools3000 To Do (My Day)"),
            "icon": "check-square",
            "enabled": true,
            "builtinPreset": true,
            "input": "smart_auto",
            "sceneTag": "smart_auto",
            "steps": ["trim_text"],
            "output": "send_to_todo",
            "hotkey": ""
        }),
    ]
}

fn workflow_token_zh(tok: &str) -> String {
    match tok {
        "selected_text" => i18n::t_or_str("workflows.tok_selected_text", "选中文字", "Selected Text"),
        "selected_files" => i18n::t_or_str("workflows.tok_selected_files", "选中文件", "Selected Files"),
        "clipboard" => i18n::t_or_str("workflows.tok_clipboard", "剪贴板", "Clipboard"),
        "region_capture" => i18n::t_or_str("workflows.tok_region_capture", "框选屏幕", "Screen Region"),
        "smart_auto" => i18n::t_or_str("workflows.tok_smart_auto", "智能识别", "Smart Auto"),
        "trim_text" => i18n::t_or_str("workflows.tok_trim_text", "去首尾空格", "Trim Spaces"),
        "clean_newlines" => i18n::t_or_str("workflows.tok_clean_newlines", "去乱换行", "Clean Wraps"),
        "normalize_spaces" => i18n::t_or_str("workflows.tok_normalize_spaces", "合并多余空格", "Normalize Spaces"),
        "to_uppercase" => i18n::t_or_str("workflows.tok_to_uppercase", "转大写", "UPPERCASE"),
        "to_lowercase" => i18n::t_or_str("workflows.tok_to_lowercase", "转小写", "lowercase"),
        "url_encode" => i18n::t_or_str("workflows.tok_url_encode", "URL 编码", "URL Encode"),
        "url_decode" => i18n::t_or_str("workflows.tok_url_decode", "URL 解码", "URL Decode"),
        "base64_encode" => i18n::t_or_str("workflows.tok_base64_encode", "Base64 编码", "Base64 Encode"),
        "base64_decode" => i18n::t_or_str("workflows.tok_base64_decode", "Base64 解码", "Base64 Decode"),
        "extract_urls" => i18n::t_or_str("workflows.tok_extract_urls", "提取网址", "Extract URLs"),
        "ocr" => i18n::t_or_str("workflows.tok_ocr", "离线识字", "Offline OCR"),
        "zh_convert" => i18n::t_or_str("workflows.tok_zh_convert", "简繁互转", "Simp/Trad"),
        "zh_to_traditional" => i18n::t_or_str("workflows.tok_zh_to_trad", "简体转繁", "To Traditional"),
        "zh_to_simplified" => i18n::t_or_str("workflows.tok_zh_to_simp", "繁体转简", "To Simplified"),
        "translate" => i18n::t_or_str("workflows.tok_translate", "智能翻译", "Translate"),
        "replace_inplace" => i18n::t_or_str("workflows.tok_replace_inplace", "原位替换", "Replace In-Place"),
        "popup_translate" => i18n::t_or_str("workflows.tok_popup_translate", "弹出译文卡", "Translate Popup"),
        "copy_clipboard" => i18n::t_or_str("workflows.tok_copy_clipboard", "写入剪贴板", "Copy to Clipboard"),
        "web_search" => i18n::t_or_str("workflows.tok_web_search", "网页搜索", "Web Search"),
        "pin_clipboard" => i18n::t_or_str("workflows.tok_pin_clipboard", "桌面贴图", "Pin to Screen"),
        "send_to_todo" => i18n::t_or_str("workflows.tok_send_to_todo", "加入待办", "Add to To Do"),
        "toast" => i18n::t_or_str("workflows.tok_toast", "轻提示展示", "Show Toast"),
        _ => i18n::t_or_str("workflows.tok_custom_step", "自定义步骤", "Custom Step"),
    }
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 动作流与超级面板工作台 (workflows)
    // ═══════════════════════════════════════════════════════════════════════════
    fn trigger_workflow_dry_run(
        &mut self,
        wf_id: &str,
        steps: &[String],
        output_action: &str,
        raw_sample: &str,
        cx: &mut Context<Self>,
    ) {
        let expanded = wf_expand_sample_escapes(raw_sample);
        if expanded.trim().is_empty() {
            self.ui_flags.insert("wf_dry_run_loading".into(), false);
            self.ui_values.insert(
                "wf_dry_run_result".into(),
                json!({
                    "success": false,
                    "id": wf_id,
                    "input": "",
                    "output": "",
                    "outputAction": output_action,
                    "providerUsed": "",
                    "error": "empty_input"
                }),
            );
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            self.ui_flags.insert("wf_dry_run_loading".into(), true);
            self.fetch_rpc_into(
                "_wf_dry_run",
                "workflow.dryRun",
                json!({
                    "id": wf_id,
                    "sampleText": expanded
                }),
                cx,
            );
        } else {
            self.ui_flags.insert("wf_dry_run_loading".into(), false);
            match wf_offline_dry_run_preview(steps, &expanded) {
                Ok(out) => {
                    self.ui_values.insert(
                        "wf_dry_run_result".into(),
                        json!({
                            "success": true,
                            "id": wf_id,
                            "input": expanded,
                            "output": out,
                            "outputAction": output_action,
                            "providerUsed": "",
                            "error": ""
                        }),
                    );
                }
                Err(err) => {
                    self.ui_values.insert(
                        "wf_dry_run_result".into(),
                        json!({
                            "success": false,
                            "id": wf_id,
                            "input": expanded,
                            "output": "",
                            "outputAction": output_action,
                            "providerUsed": "",
                            "error": err
                        }),
                    );
                }
            }
        }
        cx.notify();
    }

    pub(in crate::views::settings_view) fn render_workflows_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items: Vec<Value> = if !self.workflows_catalog.is_empty() {
            self.workflows_catalog.clone()
        } else {
            fallback_builtin_workflows()
        };

        // 从真实热键状态读取指定全局热键及其冲突状态（杜绝任何硬编码假快捷键）
        let read_real_hotkey = |hk_name: &str| -> (String, bool) {
            let from_domain = self
                .domains
                .get("hotkeys")
                .and_then(|v| v.get(hk_name))
                .and_then(Value::as_str)
                .map(str::trim)
                .map(String::from);
            let list_item = self
                .hotkeys_list
                .iter()
                .find(|it| it.get("name").and_then(Value::as_str) == Some(hk_name));
            let shortcut = from_domain
                .or_else(|| {
                    list_item
                        .and_then(|it| it.get("shortcut").and_then(Value::as_str))
                        .map(str::trim)
                        .map(String::from)
                })
                .unwrap_or_default();
            let conflict = self.hotkey_conflicts.contains_key(hk_name)
                || list_item
                    .map(|it| {
                        let c = it.get("conflict").and_then(Value::as_bool).unwrap_or(false);
                        let reg = it.get("registered").and_then(Value::as_bool);
                        let armed = it.get("armed").and_then(Value::as_bool).unwrap_or(true);
                        let ctype = it.get("conflictType").and_then(Value::as_str).unwrap_or("");
                        c || ctype.eq_ignore_ascii_case("internal")
                            || ctype.eq_ignore_ascii_case("external")
                            || (reg == Some(false) && !shortcut.is_empty() && armed)
                    })
                    .unwrap_or(false);
            (shortcut, conflict)
        };

        let (super_panel_hk, super_panel_conflict) = read_real_hotkey("Super Panel");
        let super_panel_rec = self.recording_hotkey.as_deref() == Some("Super Panel");

        let input_opts: [(&'static str, String); 5] = [
            ("selected_text", workflow_token_zh("selected_text")),
            ("selected_files", workflow_token_zh("selected_files")),
            ("clipboard", workflow_token_zh("clipboard")),
            ("region_capture", workflow_token_zh("region_capture")),
            ("smart_auto", workflow_token_zh("smart_auto")),
        ];
        let step_opts: [(&'static str, String); 15] = [
            ("clean_newlines", workflow_token_zh("clean_newlines")),
            ("trim_text", workflow_token_zh("trim_text")),
            ("normalize_spaces", workflow_token_zh("normalize_spaces")),
            ("zh_convert", workflow_token_zh("zh_convert")),
            ("zh_to_traditional", workflow_token_zh("zh_to_traditional")),
            ("zh_to_simplified", workflow_token_zh("zh_to_simplified")),
            ("translate", workflow_token_zh("translate")),
            ("ocr", workflow_token_zh("ocr")),
            ("extract_urls", workflow_token_zh("extract_urls")),
            ("to_uppercase", workflow_token_zh("to_uppercase")),
            ("to_lowercase", workflow_token_zh("to_lowercase")),
            ("url_encode", workflow_token_zh("url_encode")),
            ("url_decode", workflow_token_zh("url_decode")),
            ("base64_encode", workflow_token_zh("base64_encode")),
            ("base64_decode", workflow_token_zh("base64_decode")),
        ];
        let out_opts: [(&'static str, String); 7] = [
            ("copy_clipboard", workflow_token_zh("copy_clipboard")),
            ("replace_inplace", workflow_token_zh("replace_inplace")),
            ("popup_translate", workflow_token_zh("popup_translate")),
            ("send_to_todo", workflow_token_zh("send_to_todo")),
            ("web_search", workflow_token_zh("web_search")),
            ("pin_clipboard", workflow_token_zh("pin_clipboard")),
            ("toast", workflow_token_zh("toast")),
        ];

        // 动作流新建 / 编辑 / 复制改写草稿态
        let editing_id = self
            .ui_strings
            .get("wf_editing_id")
            .cloned()
            .unwrap_or_default();
        let is_editing = !editing_id.is_empty();
        let is_duplicating = self
            .ui_flags
            .get("wf_duplicating_preset")
            .copied()
            .unwrap_or(false);
        let draft_input = self
            .ui_strings
            .get("wf_draft_input")
            .cloned()
            .unwrap_or_else(|| self.wf_new_input.to_string());
        let draft_output = self
            .ui_strings
            .get("wf_draft_output")
            .cloned()
            .unwrap_or_else(|| self.wf_new_output.to_string());
        let draft_steps: Vec<String> = self
            .ui_values
            .get("wf_draft_steps")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![self.wf_new_step.to_string()]);

        let mut draft_preview_chips: Vec<(String, u32)> = vec![(workflow_token_zh(&draft_input), pal.accent_hex)];
        for st in &draft_steps {
            draft_preview_chips.push((workflow_token_zh(st), pal.accent_hex));
        }
        draft_preview_chips.push((workflow_token_zh(&draft_output), pal.accent_hex));

        // 实时试炼沙盒状态
        let sandbox_wf_id = self
            .ui_strings
            .get("wf_sandbox_id")
            .cloned()
            .unwrap_or_default();
        let sandbox_wf = if !sandbox_wf_id.is_empty() {
            items
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(sandbox_wf_id.as_str()))
                .cloned()
        } else {
            None
        };
        let sandbox_loading = self
            .ui_flags
            .get("wf_dry_run_loading")
            .copied()
            .unwrap_or(false);
        let sandbox_res = self.ui_values.get("wf_dry_run_result").cloned();

        let render_guide_step = |num: &'static str, label: SharedString, pal: GpuiPalette| {
            h_dir()
                .gap(px(6.0))
                .items_center()
                .child(
                    div()
                        .size(px(18.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent_text)
                        .tabular_nums()
                        .child(num),
                )
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(label),
                )
        };

        let items_count_str = items.len().to_string();

        v_flex()
            .gap(px(14.0))
            // 1. 顶部「超级面板与快捷动作」零黑话呼出引导主卡
            .child(
                gradient_hero_card(pal).child(
                    v_flex()
                        .w_full()
                        .gap(px(12.0))
                        // 第一行：标题副标 + 主操作钮组
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(12.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w(px(240.0))
                                        .gap(px(11.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(36.0))
                                                .rounded(px(9.0))
                                                .flex_shrink_0()
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(lucide_svg("zap", 17.0).text_color(pal.accent_text)),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_start_dir()
                                                .gap(px(2.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_start_dir()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or(
                                                            "workflows.hero_title",
                                                            "超级面板与快捷动作",
                                                            "Super Panel & Quick Actions",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_start_dir()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or(
                                                            "workflows.hero_subtitle",
                                                            "选中文字、文件或空白处呼出光标旁快捷菜单，一步完成翻译、去换行、识字与常用操作",
                                                            "Summon a cursor-side menu on text, files, or blank space to translate, clean wraps, OCR, and run actions in one step",
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            std_button(
                                                "wf-open-superpanel",
                                                i18n::t_or("workflows.btn_try_panel", "体验面板", "Try Panel"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "superPanel.show",
                                                    json!({}),
                                                    i18n::tr_zh_str("已在光标位置唤起上下文超级面板"),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "wf-toggle-create",
                                                if self.wf_create_open {
                                                    i18n::t_or("workflows.btn_collapse_form", "收起表单", "Hide Form")
                                                } else {
                                                    i18n::t_or("workflows.btn_new_workflow", "新建动作流", "New Workflow")
                                                },
                                                BTN_H_STANDARD,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon(if self.wf_create_open { "x" } else { "plus" }))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                if this.wf_create_open {
                                                    this.wf_create_open = false;
                                                    this.ui_strings.remove("wf_editing_id");
                                                    this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                                } else {
                                                    this.ui_strings.remove("wf_editing_id");
                                                    this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                                    this.ui_strings
                                                        .insert("wf_draft_input".into(), this.wf_new_input.to_string());
                                                    this.ui_strings
                                                        .insert("wf_draft_output".into(), this.wf_new_output.to_string());
                                                    this.ui_values
                                                        .insert("wf_draft_steps".into(), json!([this.wf_new_step]));
                                                    this.lazy_input(super::LazyInputSlot::WfName)
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.lazy_input(super::LazyInputSlot::WfDesc)
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.wf_create_open = true;
                                                    this.scroll_main_to_top();
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        // 第二行：显式标签「呼出快捷键」+ 录键槽 + 清空 + 同行「配置鼠标呼出」轻按钮
                        .child(
                            h_dir()
                                .w_full()
                                .pt(px(10.0))
                                .border_t_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .gap(px(5.0))
                                                .items_center()
                                                .child(lucide_svg("keyboard", 13.5).text_color(pal.text_secondary))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or(
                                                            "workflows.trigger_shortcut_label",
                                                            "呼出快捷键",
                                                            "Trigger Shortcut",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(
                                                    hotkey_recorder_slot(
                                                        "wf-hk-superpanel",
                                                        super_panel_rec,
                                                        super_panel_conflict,
                                                        pal,
                                                    )
                                                    .tooltip(|w, cx| {
                                                        Tooltip::new(i18n::tr_zh_str(
                                                            "点击录制或修改「呼出超级动作面板」全局快捷键",
                                                        ))
                                                        .build(w, cx)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if super_panel_rec {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_hotkey_recording("Super Panel".into(), cx);
                                                        }
                                                    }))
                                                    .child(if super_panel_rec {
                                                        sys_hotkey_recording_prompt(
                                                            i18n::t_or("workflows.recording_short", "请按键...", "Press keys..."),
                                                            pal,
                                                        )
                                                        .into_any_element()
                                                    } else if super_panel_hk.is_empty() {
                                                        sys_hotkey_empty_prompt(
                                                            i18n::t_or(
                                                                "workflows.unbound_click_to_record",
                                                                "未绑定 · 点击录制",
                                                                "Unbound · Click to record",
                                                            ),
                                                            pal,
                                                        )
                                                        .into_any_element()
                                                    } else {
                                                        kbd_combo(&super_panel_hk, pal).into_any_element()
                                                    }),
                                                ),
                                        )
                                        .when(!super_panel_hk.is_empty(), |row| {
                                            row.child(
                                                sys_flat_trash_button(
                                                    "wf-hk-superpanel-clr",
                                                    i18n::t_or("workflows.clear_shortcut_tip", "清空快捷键", "Clear shortcut"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.apply_hotkey_binding("Super Panel", "", cx);
                                                })),
                                            )
                                        }),
                                )
                                .child(
                                    std_button(
                                        "wf-goto-mouse-trigger",
                                        i18n::t_or("workflows.mouse_trigger_btn", "配置鼠标呼出", "Mouse Trigger"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("mouse"))
                                    .tooltip(i18n::t_or(
                                        "workflows.mouse_trigger_tooltip",
                                        "可在「鼠标手势」中将右中摇杆、中键单击或触发角设为「打开上下文超级面板」，实现划字不离鼠",
                                        "Assign middle-click, rocker gesture, or hot corner to \"Open Super Panel\" in Mouse Gestures for hands-free selection actions",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate("gesture", None, cx);
                                    })),
                                ),
                        )
                        // 第三行：极薄克制 3 步微引导条
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(11.0))
                                .py(px(7.5))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(render_guide_step(
                                    "1",
                                    i18n::t_or("workflows.guide_step_1", "选中任意文字或文件", "Select any text or file"),
                                    pal,
                                ))
                                .child(lucide_svg(icon_chevron_forward(), 12.5).text_color(pal.text_muted))
                                .child(render_guide_step(
                                    "2",
                                    i18n::t_or("workflows.guide_step_2", "按快捷键或鼠标呼出面板", "Open panel via shortcut or mouse"),
                                    pal,
                                ))
                                .child(lucide_svg(icon_chevron_forward(), 12.5).text_color(pal.text_muted))
                                .child(render_guide_step(
                                    "3",
                                    i18n::t_or("workflows.guide_step_3", "点选或回车一键完成", "Click or press Enter to run"),
                                    pal,
                                )),
                        ),
                ),
            )
            // 2. PopClip / Apple Shortcuts 级「动作流实时试炼沙盒」（按需展开）
            .when_some(sandbox_wf, |col, swf| {
                let swf_id = swf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let raw_name = swf.get("name").and_then(Value::as_str).unwrap_or("");
                let raw_desc = swf.get("description").and_then(Value::as_str).unwrap_or("");
                let (swf_name, _) = wf_localized_preset_meta(&swf_id, raw_name, raw_desc);
                let swf_out = swf
                    .get("output")
                    .or_else(|| swf.get("outputAction"))
                    .and_then(Value::as_str)
                    .unwrap_or("copy_clipboard")
                    .to_string();
                let swf_steps: Vec<String> = swf
                    .get("steps")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();

                let res_matches = sandbox_res
                    .as_ref()
                    .and_then(|r| r.get("id").and_then(Value::as_str))
                    .map(|rid| rid == swf_id)
                    .unwrap_or(false);
                let res_ok = res_matches
                    && sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("success").and_then(Value::as_bool))
                        .unwrap_or(false);
                let res_output = if res_matches {
                    sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("output").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };
                let res_error = if res_matches {
                    sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("error").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };
                let res_provider = if res_matches {
                    sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("providerUsed").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };

                let cur_raw_input = self
                    .lazy_input_value(super::LazyInputSlot::WfSampleText, cx);
                let expanded_preview = wf_expand_sample_escapes(&cur_raw_input);

                let id_rerun = swf_id.clone();
                let steps_rerun = swf_steps.clone();
                let out_rerun = swf_out.clone();
                let id_reset = swf_id.clone();
                let steps_reset = swf_steps.clone();
                let out_reset = swf_out.clone();
                let out_copy = res_output.clone();
                let out_label = workflow_token_zh(&swf_out);
                let arrow_icon = if is_rtl() { "arrow-left" } else { "arrow-right" };

                col.child(
                    elevated_card(pal)
                        .p(px(15.0))
                        .gap(px(12.0))
                        .border_color(pal.accent_border)
                        // 沙盒顶栏
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(7.0))
                                        .child(lucide_svg("sparkles", 14.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or(
                                                    "workflows.sandbox_title",
                                                    "动作流实时试炼沙盒",
                                                    "Live Workflow Sandbox",
                                                )),
                                        )
                                        .child(status_pill(pal.accent, swf_name.clone(), pal)),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            std_button(
                                                "wf-sandbox-rerun",
                                                i18n::t_or("workflows.sandbox_rerun", "重新试跑", "Run Again"),
                                                BTN_H_COMPACT,
                                            )
                                            .primary()
                                            .disabled(sandbox_loading)
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let sample = this
                                                    .lazy_input_value(super::LazyInputSlot::WfSampleText, cx);
                                                this.trigger_workflow_dry_run(
                                                    &id_rerun,
                                                    &steps_rerun,
                                                    &out_rerun,
                                                    &sample,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "wf-sandbox-copy",
                                                i18n::t_or("workflows.sandbox_copy_result", "复制结果", "Copy Result"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .disabled(!res_ok || res_output.is_empty())
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !out_copy.is_empty() {
                                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                                        out_copy.clone(),
                                                    ));
                                                    this.toast_text = Some((
                                                        i18n::t_or_str(
                                                            "workflows.sandbox_copied_toast",
                                                            "已将试跑结果复制到剪贴板",
                                                            "Copied sandbox output to clipboard",
                                                        ),
                                                        false,
                                                    ));
                                                    cx.notify();
                                                }
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "wf-sandbox-close",
                                                i18n::t_or("workflows.sandbox_close", "关闭", "Close"),
                                                BTN_H_COMPACT,
                                            )
                                            .ghost()
                                            .icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.remove("wf_sandbox_id");
                                                this.ui_flags.insert("wf_dry_run_loading".into(), false);
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        // 并排对比区：输入样本 -> 输出结果
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir().items_stretch())
                                .gap(px(10.0))
                                // 左栏：输入样本
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .p(px(11.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(7.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or(
                                                            "workflows.sandbox_input_label",
                                                            "输入样本",
                                                            "Sample Input",
                                                        )),
                                                )
                                                .child(
                                                    std_button(
                                                        "wf-sandbox-reset-sample",
                                                        i18n::t_or(
                                                            "workflows.sandbox_reset_sample",
                                                            "填入示例",
                                                            "Load Sample",
                                                        ),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .ghost()
                                                    .icon(t3k_btn_icon("refresh-cw"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let sample = wf_default_sample_for_steps(&steps_reset);
                                                        this.lazy_input(super::LazyInputSlot::WfSampleText)
                                                            .update(cx, |s, cx| s.set_value(sample.to_string(), window, cx));
                                                        this.trigger_workflow_dry_run(
                                                            &id_reset,
                                                            &steps_reset,
                                                            &out_reset,
                                                            sample,
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        )
                                        .child(
                                            Input::new(self.lazy_input(super::LazyInputSlot::WfSampleText))
                                                .cleanable(true),
                                        )
                                        .when(expanded_preview.contains('\n'), |box_col| {
                                            box_col.child(
                                                div()
                                                    .w_full()
                                                    .px(px(9.0))
                                                    .py(px(7.0))
                                                    .rounded(px(6.0))
                                                    .bg(pal.surface_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(expanded_preview.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "workflows.sandbox_multiline_hint",
                                                    "支持用 \\n 表示换行，实时查看合并断行与多步转换效果",
                                                    "Use \\n for line breaks to preview wrap-cleaning and multi-step output",
                                                )),
                                        ),
                                )
                                // 中间方向箭头（宽屏居中对齐）
                                .when(!is_narrow, |row| {
                                    row.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px(px(2.0))
                                            .child(lucide_svg(arrow_icon, 16.0).text_color(pal.accent_text)),
                                    )
                                })
                                // 右栏：输出结果
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .p(px(11.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(if !sandbox_loading && res_matches && !res_ok {
                                            pal.danger
                                        } else {
                                            pal.border_subtle
                                        })
                                        .gap(px(7.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or(
                                                            "workflows.sandbox_output_label",
                                                            "输出结果",
                                                            "Transformed Output",
                                                        )),
                                                )
                                                .when(!res_provider.is_empty(), |hdr| {
                                                    hdr.child(status_pill(
                                                        pal.accent,
                                                        wf_tf(
                                                            "workflows.sandbox_provider_tag",
                                                            "引擎：{{provider}}",
                                                            "Engine: {{provider}}",
                                                            &[("provider", res_provider.as_str())],
                                                        ),
                                                        pal,
                                                    ))
                                                }),
                                        )
                                        .child(if sandbox_loading {
                                            h_dir()
                                                .py(px(10.0))
                                                .gap(px(7.0))
                                                .items_center()
                                                .child(lucide_svg("loader-circle", 14.0).text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or(
                                                            "workflows.sandbox_running",
                                                            "正在实时处理示例文本...",
                                                            "Running workflow on sample text...",
                                                        )),
                                                )
                                                .into_any_element()
                                        } else if res_matches && !res_ok {
                                            div()
                                                .w_full()
                                                .px(px(9.0))
                                                .py(px(8.0))
                                                .rounded(px(6.0))
                                                .bg(pal.surface_elevated)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.danger)
                                                .child(wf_friendly_dry_run_error(&res_error))
                                                .into_any_element()
                                        } else {
                                            div()
                                                .w_full()
                                                .min_h(px(44.0))
                                                .px(px(9.0))
                                                .py(px(8.0))
                                                .rounded(px(6.0))
                                                .bg(pal.surface_elevated)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(res_output.clone())
                                                .into_any_element()
                                        })
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(wf_tf(
                                                    "workflows.sandbox_zero_side_effect",
                                                    "零剪贴板污染 · 正式触发时将执行：{{output}}",
                                                    "No clipboard changes · Live trigger output: {{output}}",
                                                    &[("output", out_label.as_str())],
                                                )),
                                        ),
                                ),
                        ),
                )
            })
            // 3. 新建 / 编辑 / 复制改写动作流表单
            .when(self.wf_create_open, |col| {
                let draft_steps_for_save = draft_steps.clone();
                let draft_input_for_save = draft_input.clone();
                let draft_output_for_save = draft_output.clone();
                let editing_id_for_save = editing_id.clone();
                let steps_len = draft_steps.len();
                let steps_len_s = steps_len.to_string();

                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_editing {
                                                    i18n::t_or(
                                                        "workflows.form_edit_title",
                                                        "编辑自定义动作流",
                                                        "Edit Custom Workflow",
                                                    )
                                                } else if is_duplicating {
                                                    i18n::t_or(
                                                        "workflows.form_duplicate_title",
                                                        "基于预设复制改写",
                                                        "Customize from Preset",
                                                    )
                                                } else {
                                                    i18n::t_or(
                                                        "workflows.form_create_title",
                                                        "新建自定义动作流",
                                                        "New Custom Workflow",
                                                    )
                                                }),
                                        )
                                        .when(is_editing, |r| {
                                            r.child(status_pill(
                                                pal.accent,
                                                i18n::t_or("workflows.form_badge_edit", "编辑模式", "Editing"),
                                                pal,
                                            ))
                                        })
                                        .when(!is_editing && is_duplicating, |r| {
                                            r.child(status_pill(
                                                pal.accent,
                                                i18n::t_or("workflows.form_badge_copy", "副本草稿", "Draft Copy"),
                                                pal,
                                            ))
                                        }),
                                )
                                .child(sys_pipeline_flow_chips(&draft_preview_chips, pal)),
                        )
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(10.0))
                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::WfName)).cleanable(true)))
                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::WfDesc)).cleanable(true))),
                        )
                        .child(
                            v_flex()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w(px(74.0))
                                                .flex_shrink_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "workflows.form_input_label",
                                                    "1. 触发场景",
                                                    "1. Trigger Context",
                                                )),
                                        )
                                        .child(
                                            h_dir().gap(px(5.0)).flex_wrap().children(input_opts.iter().map(
                                                |(val, lbl)| {
                                                    let val = *val;
                                                    let active = draft_input == val;
                                                    let v_s = val.to_string();
                                                    selectable_chip(
                                                        SharedString::from(format!("wf-in-{val}")),
                                                        lbl.clone(),
                                                        active,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.wf_new_input = val;
                                                        this.ui_strings.insert("wf_draft_input".into(), v_s.clone());
                                                        cx.notify();
                                                    }))
                                                },
                                            )),
                                        ),
                                )
                                // 多顺序处理步骤编排器
                                .child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .child(wf_tf(
                                                                    "workflows.form_steps_label",
                                                                    "2. 处理步骤（共 {{count}} 步）",
                                                                    "2. Processing Steps ({{count}})",
                                                                    &[("count", steps_len_s.as_str())],
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "workflows.form_steps_hint",
                                                                    "按顺序依次执行，支持自由增删与调整先后",
                                                                    "Runs top to bottom; add, remove, or reorder freely",
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    std_button(
                                                        "wf-add-step-btn",
                                                        i18n::t_or("workflows.form_add_step", "添加步骤", "Add Step"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .flex_shrink_0()
                                                    .disabled(steps_len >= 8)
                                                    .icon(t3k_btn_icon("plus"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut steps: Vec<String> = this
                                                            .ui_values
                                                            .get("wf_draft_steps")
                                                            .and_then(Value::as_array)
                                                            .map(|arr| {
                                                                arr.iter()
                                                                    .filter_map(Value::as_str)
                                                                    .map(String::from)
                                                                    .collect()
                                                            })
                                                            .unwrap_or_else(|| vec![this.wf_new_step.to_string()]);
                                                        if steps.len() < 8 {
                                                            let next_tok = ["trim_text", "clean_newlines", "normalize_spaces", "translate"]
                                                                .iter()
                                                                .find(|cand| !steps.iter().any(|s| s == *cand))
                                                                .copied()
                                                                .unwrap_or("trim_text");
                                                            steps.push(next_tok.to_string());
                                                            this.ui_values.insert("wf_draft_steps".into(), json!(steps));
                                                            cx.notify();
                                                        }
                                                    })),
                                                ),
                                        )
                                        .children(draft_steps.iter().enumerate().map(|(s_idx, cur_step)| {
                                            let cur_step_owned = cur_step.clone();
                                            let can_remove = steps_len > 1;
                                            let can_up = s_idx > 0;
                                            let can_down = s_idx + 1 < steps_len;
                                            let idx_str = (s_idx + 1).to_string();
                                            v_flex()
                                                .p(px(10.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(6.0))
                                                .child(
                                                    h_dir()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(8.0))
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(status_pill(
                                                                    pal.accent,
                                                                    wf_tf(
                                                                        "workflows.form_step_n",
                                                                        "步骤 {{index}}",
                                                                        "Step {{index}}",
                                                                        &[("index", idx_str.as_str())],
                                                                    ),
                                                                    pal,
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(workflow_token_zh(&cur_step_owned)),
                                                                ),
                                                        )
                                                        .child(
                                                            h_dir()
                                                                .flex_shrink_0()
                                                                .gap(px(4.0))
                                                                .items_center()
                                                                .when(can_up, |r| {
                                                                    r.child(
                                                                        std_button(
                                                                            SharedString::from(format!("wf-st-up-{s_idx}")),
                                                                            i18n::tr_zh_str("上移"),
                                                                            BTN_H_COMPACT,
                                                                        )
                                                                        .ghost()
                                                                        .icon(t3k_btn_icon("arrow-up"))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut steps: Vec<String> = this
                                                                                .ui_values
                                                                                .get("wf_draft_steps")
                                                                                .and_then(Value::as_array)
                                                                                .map(|arr| {
                                                                                    arr.iter()
                                                                                        .filter_map(Value::as_str)
                                                                                        .map(String::from)
                                                                                        .collect()
                                                                                })
                                                                                .unwrap_or_else(|| {
                                                                                    vec![this.wf_new_step.to_string()]
                                                                                });
                                                                            if s_idx > 0 && s_idx < steps.len() {
                                                                                steps.swap(s_idx - 1, s_idx);
                                                                                this.ui_values.insert(
                                                                                    "wf_draft_steps".into(),
                                                                                    json!(steps),
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        })),
                                                                    )
                                                                })
                                                                .when(can_down, |r| {
                                                                    r.child(
                                                                        std_button(
                                                                            SharedString::from(format!("wf-st-dn-{s_idx}")),
                                                                            i18n::tr_zh_str("下移"),
                                                                            BTN_H_COMPACT,
                                                                        )
                                                                        .ghost()
                                                                        .icon(t3k_btn_icon("arrow-down"))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut steps: Vec<String> = this
                                                                                .ui_values
                                                                                .get("wf_draft_steps")
                                                                                .and_then(Value::as_array)
                                                                                .map(|arr| {
                                                                                    arr.iter()
                                                                                        .filter_map(Value::as_str)
                                                                                        .map(String::from)
                                                                                        .collect()
                                                                                })
                                                                                .unwrap_or_else(|| {
                                                                                    vec![this.wf_new_step.to_string()]
                                                                                });
                                                                            if s_idx + 1 < steps.len() {
                                                                                steps.swap(s_idx, s_idx + 1);
                                                                                this.ui_values.insert(
                                                                                    "wf_draft_steps".into(),
                                                                                    json!(steps),
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        })),
                                                                    )
                                                                })
                                                                .when(can_remove, |r| {
                                                                    r.child(
                                                                        sys_flat_trash_button(
                                                                            SharedString::from(format!("wf-st-rm-{s_idx}")),
                                                                            i18n::tr_zh_str("移除此步骤"),
                                                                            pal,
                                                                        )
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut steps: Vec<String> = this
                                                                                .ui_values
                                                                                .get("wf_draft_steps")
                                                                                .and_then(Value::as_array)
                                                                                .map(|arr| {
                                                                                    arr.iter()
                                                                                        .filter_map(Value::as_str)
                                                                                        .map(String::from)
                                                                                        .collect()
                                                                                })
                                                                                .unwrap_or_else(|| {
                                                                                    vec![this.wf_new_step.to_string()]
                                                                                });
                                                                            if steps.len() > 1 && s_idx < steps.len() {
                                                                                steps.remove(s_idx);
                                                                                this.ui_values.insert(
                                                                                    "wf_draft_steps".into(),
                                                                                    json!(steps),
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        })),
                                                                    )
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    h_dir().gap(px(5.0)).flex_wrap().children(step_opts.iter().map(
                                                        |(val, lbl)| {
                                                            let val = *val;
                                                            let active = cur_step_owned == val;
                                                            let v_s = val.to_string();
                                                            selectable_chip(
                                                                SharedString::from(format!("wf-st-{s_idx}-{val}")),
                                                                lbl.clone(),
                                                                active,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut steps: Vec<String> = this
                                                                    .ui_values
                                                                    .get("wf_draft_steps")
                                                                    .and_then(Value::as_array)
                                                                    .map(|arr| {
                                                                        arr.iter()
                                                                            .filter_map(Value::as_str)
                                                                            .map(String::from)
                                                                            .collect()
                                                                    })
                                                                    .unwrap_or_else(|| {
                                                                        vec![this.wf_new_step.to_string()]
                                                                    });
                                                                if s_idx < steps.len() {
                                                                    steps[s_idx] = v_s.clone();
                                                                }
                                                                if s_idx == 0 {
                                                                    this.wf_new_step = val;
                                                                }
                                                                this.ui_values
                                                                    .insert("wf_draft_steps".into(), json!(steps));
                                                                cx.notify();
                                                            }))
                                                        },
                                                    )),
                                                )
                                        })),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w(px(74.0))
                                                .flex_shrink_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "workflows.form_output_label",
                                                    "3. 完成输出",
                                                    "3. Output Action",
                                                )),
                                        )
                                        .children(out_opts.iter().map(|(val, lbl)| {
                                            let val = *val;
                                            let active = draft_output == val;
                                            let v_s = val.to_string();
                                            selectable_chip(
                                                SharedString::from(format!("wf-out-{val}")),
                                                lbl.clone(),
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.wf_new_output = val;
                                                this.ui_strings.insert("wf_draft_output".into(), v_s.clone());
                                                cx.notify();
                                            }))
                                        })),
                                ),
                        )
                        .child(
                            h_dir()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("wf-create-cancel", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                        .ghost()
                                        .flex_shrink_0()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.wf_create_open = false;
                                            this.ui_strings.remove("wf_editing_id");
                                            this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                            this.lazy_input(super::LazyInputSlot::WfName)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.lazy_input(super::LazyInputSlot::WfDesc)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button(
                                        "wf-create-save",
                                        if is_editing {
                                            i18n::t_or("workflows.form_save_edit", "保存修改", "Save Changes")
                                        } else {
                                            i18n::t_or("workflows.form_save_new", "保存动作流", "Save Workflow")
                                        },
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name = this
                                            .lazy_input(super::LazyInputSlot::WfName)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if name.is_empty() {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "workflows.form_name_required",
                                                    "请先填写动作流名称",
                                                    "Please enter a workflow name",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let desc = this
                                            .lazy_input(super::LazyInputSlot::WfDesc)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let editing_existing = !editing_id_for_save.is_empty();
                                        let wf_id = if editing_existing {
                                            editing_id_for_save.clone()
                                        } else {
                                            let unix_ms = SystemTime::now()
                                                .duration_since(UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0);
                                            format!("workflow.custom_{unix_ms}")
                                        };
                                        let existing_wf = if editing_existing {
                                            this.workflows_catalog
                                                .iter()
                                                .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id.as_str()))
                                        } else {
                                            None
                                        };
                                        let keep_enabled = existing_wf
                                            .and_then(|w| w.get("enabled").and_then(Value::as_bool))
                                            .unwrap_or(true);
                                        let keep_hotkey = existing_wf
                                            .and_then(|w| w.get("hotkey").and_then(Value::as_str))
                                            .unwrap_or("")
                                            .to_string();
                                        let payload = json!({
                                            "id": wf_id,
                                            "name": name,
                                            "description": desc,
                                            "enabled": keep_enabled,
                                            "hotkey": keep_hotkey,
                                            "input": draft_input_for_save,
                                            "steps": draft_steps_for_save,
                                            "output": draft_output_for_save,
                                            "icon": "zap"
                                        });
                                        this.lazy_input(super::LazyInputSlot::WfName)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.lazy_input(super::LazyInputSlot::WfDesc)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.ui_strings.remove("wf_editing_id");
                                        this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                        this.ui_values
                                            .insert("wf_draft_steps".into(), json!([this.wf_new_step]));
                                        this.wf_create_open = false;
                                        this.invoke_host_action_and_refresh(
                                            "workflow.save",
                                            payload,
                                            if editing_existing {
                                                i18n::tr_zh_str("已更新自定义动作流")
                                            } else {
                                                i18n::tr_zh_str("已创建并保存自定义动作流")
                                            },
                                            "workflows",
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
            })
            // 4. 全部动作流标题栏 + 轻巧「配置翻译引擎」快捷直达
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        section_heading(
                            wf_tf(
                                "workflows.list_heading",
                                "全部动作流 ({{count}})",
                                "All Workflows ({{count}})",
                                &[("count", items_count_str.as_str())],
                            ),
                            pal,
                        )
                        .text_start_dir(),
                    )
                    .child(
                        std_button(
                            "wf-goto-ocr-translate",
                            i18n::t_or(
                                "workflows.config_translate_engine",
                                "配置翻译引擎",
                                "Translation Settings",
                            ),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("sliders-horizontal"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate("ocr", Some("translate".to_string()), cx);
                        })),
                    ),
            )
            // 5. 平等独立绑热键的动作流列表（人话场景胶囊 + 自然语言步骤流 + 试跑对比/框选体验 + 复制改写）
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(items.into_iter().enumerate().map(|(idx, wf)| {
                        let id = wf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let raw_name = wf.get("name").and_then(Value::as_str).unwrap_or("");
                        let raw_desc = wf.get("description").and_then(Value::as_str).unwrap_or("");
                        let (loc_name, loc_desc) = wf_localized_preset_meta(&id, raw_name, raw_desc);
                        let name = if loc_name.trim().is_empty() {
                            i18n::tr_zh_str("未命名动作流")
                        } else {
                            loc_name
                        };
                        let desc = loc_desc;
                        let icon_name = wf_safe_icon_name(wf.get("icon").and_then(Value::as_str).unwrap_or("zap"));
                        let enabled = wf.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let is_builtin = wf
                            .get("builtinPreset")
                            .and_then(Value::as_bool)
                            .unwrap_or(id.starts_with("preset."));
                        let inp_tok = wf
                            .get("input")
                            .or_else(|| wf.get("inputSource"))
                            .and_then(Value::as_str)
                            .unwrap_or("selected_text")
                            .to_string();
                        let scene_tag = wf
                            .get("sceneTag")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(inp_tok.as_str())
                            .to_string();
                        let (scene_icon, scene_label) = wf_scene_tag_meta(&scene_tag);
                        let out_tok = wf
                            .get("output")
                            .or_else(|| wf.get("outputAction"))
                            .and_then(Value::as_str)
                            .unwrap_or("copy_clipboard")
                            .to_string();
                        let all_steps: Vec<String> = wf
                            .get("steps")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect()
                            })
                            .unwrap_or_default();

                        let linked_hk_name = wf_linked_global_hotkey(&id);
                        let is_capture_flow =
                            inp_tok == "region_capture" || all_steps.iter().any(|s| s == "ocr");
                        let is_sandbox_active = sandbox_wf_id == id;

                        // 行内专属热键状态（内置单源预设对齐全局热键一览，其余走 workflow:<id>）
                        let inline_target = format!("workflow:{id}");
                        let (row_hk, row_hk_rec, row_hk_conflict) = if let Some(hk_name) = linked_hk_name {
                            let (real_hk, real_conflict) = read_real_hotkey(hk_name);
                            let real_rec = self.recording_hotkey.as_deref() == Some(hk_name);
                            let hk = if !real_hk.is_empty() || is_ipc_connected() {
                                real_hk
                            } else {
                                wf.get("hotkey").and_then(Value::as_str).unwrap_or("").trim().to_string()
                            };
                            (hk, real_rec, real_conflict)
                        } else {
                            let registered_name = format!("Workflow: {id}");
                            let (reg_hk, reg_conflict) = read_real_hotkey(&registered_name);
                            let catalog_hk = wf
                                .get("hotkey")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let hk = if !catalog_hk.is_empty() { catalog_hk } else { reg_hk };
                            let rec = self.inline_hotkey_target.as_deref() == Some(inline_target.as_str());
                            (hk, rec, reg_conflict)
                        };

                        // 自然语言步骤流（>3 步折叠为 +{rem} 步并挂完整链路 Tooltip）
                        let mut full_chain_parts: Vec<String> = vec![workflow_token_zh(&inp_tok)];
                        for st in &all_steps {
                            full_chain_parts.push(workflow_token_zh(st));
                        }
                        full_chain_parts.push(workflow_token_zh(&out_tok));
                        let full_chain_tip = i18n::tr_zh_fmt_str(
                            "完整执行链路：{{v1}}",
                            &[("v1", &full_chain_parts.join(" -> "))],
                        );

                        let flow_el = if all_steps.len() <= 3 {
                            let chip_steps: Vec<(String, u32)> = full_chain_parts
                                .iter()
                                .map(|lbl| (lbl.clone(), pal.accent_hex))
                                .collect();
                            sys_pipeline_flow_chips(&chip_steps, pal).into_any_element()
                        } else {
                            let rem = all_steps.len() - 3;
                            let mut row = h_dir().gap(px(5.0)).items_center().flex_wrap();
                            let visible_prefix: Vec<String> = std::iter::once(workflow_token_zh(&inp_tok))
                                .chain(all_steps.iter().take(3).map(|s| workflow_token_zh(s)))
                                .collect();
                            for (pi, lbl) in visible_prefix.into_iter().enumerate() {
                                if pi > 0 {
                                    row = row.child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted));
                                }
                                row = row.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(lbl),
                                );
                            }
                            let tip_more = full_chain_tip.clone();
                            row = row
                                .child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("wf-more-steps-{idx}")))
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .tooltip(move |w, cx| Tooltip::new(tip_more.clone()).build(w, cx))
                                        .child(i18n::tr_zh_fmt_str("+{{rem}} 步", &[("rem", &format!("{}", rem))])),
                                )
                                .child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.wash_strong)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(workflow_token_zh(&out_tok)),
                                );
                            row.into_any_element()
                        };

                        let id_run = id.clone();
                        let name_run = name.clone();
                        let steps_run = all_steps.clone();
                        let out_run = out_tok.clone();
                        let wf_for_toggle = wf.clone();
                        let hk_for_toggle = row_hk.clone();
                        let id_del = id.clone();
                        let name_del = name.clone();
                        let id_edit = id.clone();
                        let name_edit = name.clone();
                        let desc_edit = desc.clone();
                        let inp_edit = inp_tok.clone();
                        let out_edit = out_tok.clone();
                        let steps_edit = if all_steps.is_empty() {
                            vec!["clean_newlines".to_string()]
                        } else {
                            all_steps.clone()
                        };
                        let name_dup = name.clone();
                        let desc_dup = desc.clone();
                        let inp_dup = inp_tok.clone();
                        let out_dup = out_tok.clone();
                        let steps_dup = steps_edit.clone();
                        let id_clr_hk = id.clone();
                        let name_clr_hk = name.clone();
                        let target_rec = inline_target.clone();
                        let hk_tip = if linked_hk_name.is_some() {
                            i18n::t_or(
                                "workflows.translate_inplace_hotkey_tooltip",
                                "点击录制或修改该内置功能的全局快捷键（与全局热键一览同步）",
                                "Click to record or edit this global shortcut (synced with Global Hotkeys)",
                            )
                        } else {
                            i18n::t_or(
                                "workflows.row_hotkey_tooltip",
                                "点击为该动作流录制专属全局快捷键（Backspace 清空 · Esc 取消）",
                                "Click to record a dedicated global shortcut for this workflow (Backspace to clear · Esc to cancel)",
                            )
                        };

                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(13.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .when(is_sandbox_active, |r| r.bg(pal.surface_elevated))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            // 左侧：图标 + 标题 + 人话场景小胶囊 + 描述 + 自然语言步骤流
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .overflow_hidden()
                                    .gap(px(5.5))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(lucide_svg(icon_name, 14.5).flex_shrink_0().text_color(pal.accent_text))
                                            .child(truncated_text_with_tooltip(
                                                SharedString::from(format!("wf-name-{idx}")),
                                                name,
                                                crate::typography::TYPE_BODY,
                                                FontWeight::SEMIBOLD,
                                                pal.text_primary,
                                            ))
                                            // 人话场景小胶囊
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .px(px(7.5))
                                                    .py(px(2.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .child(lucide_svg(scene_icon, 11.5).text_color(pal.accent_text))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(scene_label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(6.5))
                                                    .py(px(2.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(if is_builtin {
                                                        i18n::t_or("workflows.badge_builtin", "预设", "Preset")
                                                    } else {
                                                        i18n::t_or("workflows.badge_custom", "自定义", "Custom")
                                                    }),
                                            ),
                                    )
                                    .when(!desc.is_empty(), |c| {
                                        c.child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("wf-desc-{idx}")),
                                                desc,
                                                crate::typography::TYPE_CAPTION,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full(),
                                        )
                                    })
                                    .child(flow_el),
                            )
                            // 右侧：专属快捷键录键槽 + 开关 + 试跑对比/框选体验 + 复制改写/编辑/删除
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    // 行内专属快捷键录键槽
                                    .child(
                                        h_dir()
                                            .gap(px(4.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .child(
                                                        hotkey_recorder_slot(
                                                            SharedString::from(format!("wf-row-hk-{idx}")),
                                                            row_hk_rec,
                                                            row_hk_conflict,
                                                            pal,
                                                        )
                                                        .tooltip(move |w, cx| Tooltip::new(hk_tip.clone()).build(w, cx))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if let Some(hk_name) = linked_hk_name {
                                                                if row_hk_rec {
                                                                    this.cancel_hotkey_recording(cx);
                                                                } else {
                                                                    this.begin_hotkey_recording(hk_name.into(), cx);
                                                                }
                                                            } else if row_hk_rec {
                                                                this.cancel_hotkey_recording(cx);
                                                            } else {
                                                                this.begin_inline_hotkey_recording(
                                                                    target_rec.clone(),
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                        }))
                                                        .child(if row_hk_rec {
                                                            sys_hotkey_recording_prompt(
                                                                i18n::t_or(
                                                                    "workflows.recording_short",
                                                                    "请按键...",
                                                                    "Press keys...",
                                                                ),
                                                                pal,
                                                            )
                                                            .into_any_element()
                                                        } else if row_hk.is_empty() {
                                                            h_dir()
                                                                .px(px(4.0))
                                                                .gap(px(4.5))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg("keyboard", 12.5)
                                                                        .text_color(pal.text_muted),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .whitespace_nowrap()
                                                                        .child(i18n::t_or(
                                                                            "workflows.set_key_compact",
                                                                            "设热键",
                                                                            "Set Key",
                                                                        )),
                                                                )
                                                                .into_any_element()
                                                        } else {
                                                            kbd_combo(&row_hk, pal).into_any_element()
                                                        }),
                                                    ),
                                            )
                                            .when(!row_hk.is_empty(), |hk_row| {
                                                hk_row.child(
                                                    sys_flat_trash_button(
                                                        SharedString::from(format!("wf-row-hk-clr-{idx}")),
                                                        i18n::t_or(
                                                            "workflows.clear_workflow_hotkey_tip",
                                                            "清空该动作流快捷键",
                                                            "Clear workflow shortcut",
                                                        ),
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(hk_name) = linked_hk_name {
                                                            this.apply_hotkey_binding(hk_name, "", cx);
                                                        } else {
                                                            for it in &mut this.workflows_catalog {
                                                                if it.get("id").and_then(Value::as_str)
                                                                    == Some(id_clr_hk.as_str())
                                                                {
                                                                    if let Some(obj) = it.as_object_mut() {
                                                                        obj.insert("hotkey".into(), json!(""));
                                                                    }
                                                                }
                                                            }
                                                            let cleared_msg = wf_tf(
                                                                "workflows.cleared_workflow_hotkey_toast",
                                                                "已清空「{{name}}」快捷键",
                                                                "Cleared shortcut for \"{{name}}\"",
                                                                &[("name", name_clr_hk.as_str())],
                                                            );
                                                            if is_ipc_connected() {
                                                                this.invoke_host_action_and_refresh(
                                                                    "workflow.setHotkey",
                                                                    json!({ "id": id_clr_hk, "hotkey": "" }),
                                                                    cleared_msg,
                                                                    "workflows",
                                                                    cx,
                                                                );
                                                            } else {
                                                                this.toast_text = Some((cleared_msg, false));
                                                                cx.notify();
                                                            }
                                                        }
                                                    })),
                                                )
                                            }),
                                    )
                                    // 启停开关
                                    .child(
                                        Switch::new(SharedString::from(format!("wf-sw-{idx}")))
                                            .checked(enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let mut patched = wf_for_toggle.clone();
                                                if let Some(obj) = patched.as_object_mut() {
                                                    obj.insert("enabled".into(), json!(*next_en));
                                                    obj.insert("hotkey".into(), json!(hk_for_toggle));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "workflow.save",
                                                    patched,
                                                    if *next_en {
                                                        i18n::tr_zh_str("已启用动作流")
                                                    } else {
                                                        i18n::tr_zh_str("已停用动作流")
                                                    },
                                                    "workflows",
                                                    cx,
                                                );
                                            })),
                                    )
                                    // 框选体验 / 试跑对比按钮
                                    .child(if is_capture_flow {
                                        std_button(
                                            SharedString::from(format!("wf-run-{idx}")),
                                            i18n::t_or("workflows.btn_try_capture", "框选体验", "Try Capture"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(!enabled)
                                        .icon(t3k_btn_icon("scan-text"))
                                        .when(!enabled, |b| {
                                            b.tooltip(i18n::t_or(
                                                "workflows.disabled_try_tip",
                                                "该动作流已停用，请先开启开关后再体验",
                                                "This workflow is disabled. Turn on the switch first to try it.",
                                            ))
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "workflow.execute",
                                                json!({ "id": id_run }),
                                                i18n::tr_zh_fmt_str(
                                                    "已执行动作流「{{name_run}}」",
                                                    &[("name_run", name_run.as_str())],
                                                ),
                                                cx,
                                            );
                                        }))
                                    } else {
                                        let btn = std_button(
                                            SharedString::from(format!("wf-run-{idx}")),
                                            if is_sandbox_active {
                                                i18n::t_or("workflows.btn_dry_run_active", "试跑中", "Testing")
                                            } else {
                                                i18n::t_or("workflows.btn_dry_run", "试跑对比", "Try It")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0()
                                        .disabled(!enabled)
                                        .icon(t3k_btn_icon("play"))
                                        .when(!enabled, |b| {
                                            b.tooltip(i18n::t_or(
                                                "workflows.disabled_try_tip",
                                                "该动作流已停用，请先开启开关后再体验",
                                                "This workflow is disabled. Turn on the switch first to try it.",
                                            ))
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ui_strings.insert("wf_sandbox_id".into(), id_run.clone());
                                            let cur_sample = this
                                                .lazy_input_value(super::LazyInputSlot::WfSampleText, cx);
                                            let effective_sample = if cur_sample.trim().is_empty() {
                                                let def_s = wf_default_sample_for_steps(&steps_run).to_string();
                                                this.lazy_input(super::LazyInputSlot::WfSampleText)
                                                    .update(cx, |s, cx| s.set_value(def_s.clone(), window, cx));
                                                def_s
                                            } else {
                                                cur_sample
                                            };
                                            this.scroll_main_to_top();
                                            this.trigger_workflow_dry_run(
                                                &id_run,
                                                &steps_run,
                                                &out_run,
                                                &effective_sample,
                                                cx,
                                            );
                                        }));
                                        if is_sandbox_active {
                                            btn.primary()
                                        } else {
                                            btn.outline()
                                        }
                                    })
                                    // 内置预设：复制改写；自定义动作流：编辑 + 删除
                                    .when(is_builtin, |r| {
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("wf-dup-{idx}")),
                                                i18n::t_or("workflows.btn_duplicate", "复制改写", "Duplicate"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("copy"))
                                            .tooltip(i18n::t_or(
                                                "workflows.btn_duplicate_tooltip",
                                                "复制为自定义动作流以自由修改步骤",
                                                "Duplicate as a custom workflow to freely customize steps",
                                            ))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let copy_suffix = i18n::t_or_str(
                                                    "workflows.duplicate_copy_suffix",
                                                    "副本",
                                                    "Copy",
                                                );
                                                let copy_name = format!("{name_dup} {copy_suffix}");
                                                this.ui_strings.remove("wf_editing_id");
                                                this.ui_flags.insert("wf_duplicating_preset".into(), true);
                                                this.ui_strings.insert("wf_draft_input".into(), inp_dup.clone());
                                                this.ui_strings.insert("wf_draft_output".into(), out_dup.clone());
                                                this.ui_values.insert("wf_draft_steps".into(), json!(steps_dup));
                                                this.lazy_input(super::LazyInputSlot::WfName)
                                                    .update(cx, |s, cx| s.set_value(copy_name, window, cx));
                                                let de = desc_dup.clone();
                                                this.lazy_input(super::LazyInputSlot::WfDesc)
                                                    .update(cx, |s, cx| s.set_value(de, window, cx));
                                                this.wf_create_open = true;
                                                this.scroll_main_to_top();
                                                this.toast_text = Some((
                                                    wf_tf(
                                                        "workflows.duplicate_loaded_toast",
                                                        "已基于「{{name}}」创建副本草稿，可自由增删步骤后保存",
                                                        "Duplicated \"{{name}}\" into the editor. Customize steps and save.",
                                                        &[("name", name_dup.as_str())],
                                                    ),
                                                    false,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(!is_builtin, |r| {
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("wf-edit-{idx}")),
                                                i18n::tr_zh_str("编辑"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("pencil"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_strings.insert("wf_editing_id".into(), id_edit.clone());
                                                this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                                this.ui_strings.insert("wf_draft_input".into(), inp_edit.clone());
                                                this.ui_strings.insert("wf_draft_output".into(), out_edit.clone());
                                                this.ui_values.insert("wf_draft_steps".into(), json!(steps_edit));
                                                let ne = name_edit.clone();
                                                let de = desc_edit.clone();
                                                this.lazy_input(super::LazyInputSlot::WfName)
                                                    .update(cx, |s, cx| s.set_value(ne, window, cx));
                                                this.lazy_input(super::LazyInputSlot::WfDesc)
                                                    .update(cx, |s, cx| s.set_value(de, window, cx));
                                                this.wf_create_open = true;
                                                this.scroll_main_to_top();
                                                this.toast_text = Some((
                                                    i18n::tr_zh_fmt_str(
                                                        "已载入动作流「{{name_edit}}」，修改后点击「保存修改」生效",
                                                        &[("name_edit", name_edit.as_str())],
                                                    ),
                                                    false,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(!is_builtin, |r| {
                                        r.child(
                                            sys_flat_trash_button(
                                                SharedString::from(format!("wf-del-{idx}")),
                                                i18n::tr_zh_str("删除自定义动作流"),
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_confirm_modal(
                                                    i18n::tr_zh_str("确认删除自定义动作流"),
                                                    i18n::tr_zh_fmt_str(
                                                        "确定要永久删除自定义动作流「{{name_del}}」吗？删除后将立即从上下文超级面板中移除，无法撤销。",
                                                        &[("name_del", name_del.as_str())],
                                                    ),
                                                    i18n::tr_zh_str("确认删除"),
                                                    true,
                                                    "workflow.delete",
                                                    json!({ "id": id_del }),
                                                    i18n::tr_zh_fmt_str(
                                                        "已删除自定义动作流「{{name_del}}」",
                                                        &[("name_del", name_del.as_str())],
                                                    ),
                                                    "workflows",
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            )
                    })),
            )
    }

}
