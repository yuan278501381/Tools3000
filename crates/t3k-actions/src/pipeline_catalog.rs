//! `ActionPipelineEngine` 超级面板推荐、内置项显隐控制与 `workflow.getAll` 全量能力目录序列化。
//!
//! 从 `pipeline.rs` 拆出以保持核心执行管线与目录/推荐组装高内聚解耦，每个源码文件严格 `<= 2200` 行。

use std::collections::HashSet;
use std::path::Path;

use serde_json::{Value, json};
use t3k_i18n::{UiLanguage, resolve_ui_language};

use crate::constants::{
    CFG_SUPER_PANEL_HIDDEN_BUILTINS, RECOMMENDED_MOUSE_DRAG_TRIGGERS,
    TRANSLATE_IN_PLACE_PRESET_ID, ZH_CONVERT_PRESET_ID,
};
use crate::pipeline::{
    ActionContextKind, ActionPipelineEngine, DetectedContextSnapshot, RecommendedActionChip,
    SUPER_PANEL_BUILTIN_CATALOG, classify_context, is_app_allowed_for_workflow, is_image_file_path,
    normalize_category, truncate_preview_utf8, workflow_to_json,
};
use crate::script_runner::detect_installed_interpreters;
use crate::text_transforms::contains_han_characters;

impl ActionPipelineEngine {
    pub fn get_super_panel_hidden_builtin_ids(&self) -> Vec<String> {
        let raw: Vec<String> = self
            .config
            .get_or(CFG_SUPER_PANEL_HIDDEN_BUILTINS, Vec::new());
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for item in raw {
            let trimmed = item.trim();
            if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
                .iter()
                .find(|s| s.id == trimmed || s.action_id == trimmed)
                && seen.insert(spec.id)
            {
                out.push(spec.id.to_string());
            }
        }
        out
    }

    pub fn set_super_panel_hidden_builtin_ids(&self, hidden_ids: &[String]) -> Result<bool, String> {
        let mut seen = HashSet::new();
        let mut cleaned = Vec::new();
        for item in hidden_ids {
            let trimmed = item.trim();
            if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
                .iter()
                .find(|s| s.id == trimmed || s.action_id == trimmed)
                && seen.insert(spec.id)
            {
                cleaned.push(Value::String(spec.id.to_string()));
            }
        }
        self.config
            .set_value(CFG_SUPER_PANEL_HIDDEN_BUILTINS, Value::Array(cleaned))
    }

    /// 序列化超级面板内置项清单（供 `workflow.getAll` 与 `workflow.setSuperPanelBuiltins`）。
    pub fn build_super_panel_builtins_json(&self, is_chinese_ui: bool) -> Value {
        let hidden: HashSet<String> = self
            .get_super_panel_hidden_builtin_ids()
            .into_iter()
            .collect();
        let arr: Vec<Value> = SUPER_PANEL_BUILTIN_CATALOG
            .iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "title": if is_chinese_ui { entry.zh_title } else { entry.en_title },
                    "desc": if is_chinese_ui { entry.zh_desc } else { entry.en_desc },
                    "group": entry.group,
                    "visible": !hidden.contains(entry.id),
                    "actionId": entry.action_id,
                    "icon": entry.icon,
                    "triggerScene": entry.trigger_scene,
                    "triggerHintZh": entry.trigger_hint_zh,
                    "triggerHintEn": entry.trigger_hint_en,
                })
            })
            .collect();
        Value::Array(arr)
    }

    /// 序列化动作流 2.0 统一强类型能力清单（1:1 对齐 `main:getCapabilitiesJson`）。
    pub fn get_capabilities_json(&self) -> Value {
        let step_meta = |id: &str,
                         cat: &str,
                         in_ty: &str,
                         out_ty: &str,
                         requires_param: bool,
                         params: &[&str]|
         -> Value {
            let mut m = json!({
                "id": id,
                "category": cat,
                "inputType": in_ty,
                "outputType": out_ty,
                "requiresParam": requires_param,
            });
            if !params.is_empty()
                && let Some(obj) = m.as_object_mut()
            {
                obj.insert("params".to_string(), json!(params));
            }
            m
        };

        let steps = vec![
            step_meta("trim_text", "text", "text", "text", false, &[]),
            step_meta("clean_newlines", "text", "text", "text", false, &[]),
            step_meta("normalize_spaces", "text", "text", "text", false, &[]),
            step_meta("normalize_punctuation", "text", "text", "text", false, &[]),
            step_meta("strip_markdown", "text", "text", "text", false, &[]),
            step_meta("dedupe_lines", "text", "text", "text", false, &[]),
            step_meta("sort_lines", "text", "text", "text", false, &[]),
            step_meta("to_uppercase", "text", "text", "text", false, &[]),
            step_meta("to_lowercase", "text", "text", "text", false, &[]),
            step_meta("to_camel_case", "text", "text", "text", false, &[]),
            step_meta("to_snake_case", "text", "text", "text", false, &[]),
            step_meta("to_pascal_case", "text", "text", "text", false, &[]),
            step_meta("to_kebab_case", "text", "text", "text", false, &[]),
            step_meta("to_constant_case", "text", "text", "text", false, &[]),
            step_meta("json_format", "text", "text", "text", false, &[]),
            step_meta("json_minify", "text", "text", "text", false, &[]),
            step_meta("timestamp_convert", "text", "text", "text", false, &[]),
            step_meta("word_count", "text", "text", "text", false, &[]),
            step_meta("url_encode", "text", "text", "text", false, &[]),
            step_meta("url_decode", "text", "text", "text", false, &[]),
            step_meta("base64_encode", "text", "text", "text", false, &[]),
            step_meta("base64_decode", "text", "text", "text", false, &[]),
            step_meta("extract_urls", "text", "text", "text", false, &[]),
            step_meta(
                "regex_replace",
                "text",
                "text",
                "text",
                true,
                &["stepPattern", "stepReplacement"],
            ),
            step_meta(
                "wrap_template",
                "text",
                "text",
                "text",
                true,
                &["stepReplacement"],
            ),
            step_meta("zh_convert", "text", "text", "text", false, &[]),
            step_meta("zh_to_traditional", "text", "text", "text", false, &[]),
            step_meta("zh_to_simplified", "text", "text", "text", false, &[]),
            step_meta("translate", "text", "text", "text", false, &[]),
            step_meta("file_extract_paths", "file", "files", "text", false, &[]),
            step_meta("file_extract_names", "file", "files", "text", false, &[]),
            step_meta("file_sha256", "file", "files", "text", false, &[]),
            step_meta("file_md5", "file", "files", "text", false, &[]),
            step_meta("ocr_extract", "image", "image", "text", false, &[]),
            step_meta("ocr_vlm", "image", "image", "text", false, &[]),
            step_meta("image_translate", "image", "image", "image", false, &[]),
            step_meta("qr_decode", "image", "image", "text", false, &[]),
            step_meta("image_copy", "image", "image", "image", false, &[]),
            step_meta("image_save", "image", "image", "image", false, &[]),
            step_meta("lua_inline", "script", "text", "text", true, &["luaScript"]),
            step_meta(
                "external_script",
                "script",
                "text",
                "text",
                true,
                &["externalScript"],
            ),
        ];

        json!({
            "inputs": [
                { "id": "selected_text", "outputType": "text" },
                { "id": "selected_files", "outputType": "files" },
                { "id": "clipboard", "outputType": "any" },
                { "id": "region_capture", "outputType": "image" },
                { "id": "smart_auto", "outputType": "any" },
            ],
            "steps": steps,
            "outputs": [
                { "id": "copy_clipboard", "accepts": ["text", "image"] },
                { "id": "replace_inplace", "accepts": ["text"] },
                { "id": "popup_translate", "accepts": ["text", "image"] },
                { "id": "open_translator", "accepts": ["text"] },
                { "id": "pin_clipboard", "accepts": ["text", "image", "files"] },
                { "id": "send_to_todo", "accepts": ["text", "files"] },
                { "id": "web_search", "accepts": ["text"] },
                { "id": "save_file", "accepts": ["text", "image"] },
                { "id": "toast", "accepts": ["text"] },
                { "id": "silent", "accepts": ["text", "image", "files"] },
            ],
            "mouseDragTriggers": RECOMMENDED_MOUSE_DRAG_TRIGGERS,
            "mouseDragModifiers": ["ctrl", "alt", "shift"],
            "mouseDragButtons": ["left", "right", "middle", "x1", "x2"],
        })
    }

    /// 按当前上下文生成排序后的超级面板推荐动作胶囊列表（1:1 含 `builtin_preset` + 4 兜底工具）。
    pub fn build_recommended_actions(
        &self,
        ctx: &DetectedContextSnapshot,
        is_chinese_ui: bool,
        filter_query: &str,
    ) -> Vec<RecommendedActionChip> {
        let kind = classify_context(ctx);
        let hidden: HashSet<String> = self
            .get_super_panel_hidden_builtin_ids()
            .into_iter()
            .collect();
        let mut chips = Vec::with_capacity(24);

        let mut push_builtin = |builtin_id: &str, priority: i32| {
            if hidden.contains(builtin_id) {
                return;
            }
            if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
                .iter()
                .find(|s| s.id == builtin_id)
            {
                chips.push(RecommendedActionChip {
                    action_id: spec.action_id.to_string(),
                    label: if is_chinese_ui {
                        spec.zh_title.to_string()
                    } else {
                        spec.en_title.to_string()
                    },
                    subtitle: if is_chinese_ui {
                        spec.zh_desc.to_string()
                    } else {
                        spec.en_desc.to_string()
                    },
                    icon: spec.icon.to_string(),
                    category: spec.group.to_string(),
                    priority,
                    builtin_id: spec.id.to_string(),
                    workflow_category: String::new(),
                });
            }
        };

        match kind {
            ActionContextKind::SelectedText
            | ActionContextKind::UrlText
            | ActionContextKind::CodeOrJsonText => {
                if kind == ActionContextKind::UrlText {
                    push_builtin("sp.ctx.open_url", 120);
                }
                push_builtin("sp.ctx.quick_translate", 105);
                push_builtin("sp.ctx.web_search", 94);
                push_builtin("sp.ctx.base64_encode", 86);
                push_builtin("sp.ctx.url_encode", 84);
            }
            ActionContextKind::SelectedFiles => {
                let first_is_img = ctx
                    .selected_files
                    .first()
                    .is_some_and(|p| is_image_file_path(p));
                push_builtin("sp.ctx.quicklook", 120);
                if first_is_img {
                    push_builtin("sp.ctx.pin_image_file", 112);
                    push_builtin("sp.ctx.picasa_viewer", 108);
                }
                push_builtin("sp.ctx.file_locksmith", 102);
                push_builtin("sp.ctx.copy_file_paths", 96);
            }
            ActionContextKind::ClipboardImage => {
                push_builtin("sp.ctx.paste_as_pin", 120);
            }
            ActionContextKind::General => {
                push_builtin("sp.tool.screenshot", 110);
                push_builtin("sp.tool.search", 96);
                push_builtin("sp.tool.clipboard", 92);
                push_builtin("sp.tool.todo", 88);
                push_builtin("sp.tool.window_switch", 84);
            }
        }

        // 单一事实源：同时纳入已启用且符合当前场景的内置预设动作流与用户自定义动作流
        let is_text_ctx = matches!(
            kind,
            ActionContextKind::SelectedText
                | ActionContextKind::UrlText
                | ActionContextKind::CodeOrJsonText
        );
        let has_han_chars = is_text_ctx && contains_han_characters(&ctx.selected_text);

        for wf in self.list_all_workflows() {
            if !wf.enabled || !is_app_allowed_for_workflow(&wf, &ctx.foreground_process) {
                continue;
            }
            let wf_cat = normalize_category(&wf.category);

            if wf.builtin_preset {
                let (matched, label, subtitle, default_cat, prio) = match wf.id.as_str() {
                    TRANSLATE_IN_PLACE_PRESET_ID => (
                        is_text_ctx,
                        if is_chinese_ui {
                            wf.name.clone()
                        } else {
                            "Translate & Replace In-Place".to_string()
                        },
                        if is_chinese_ui {
                            if ctx.is_editable_focus {
                                "5 护栏静默替换当前选字".to_string()
                            } else {
                                "只读区域自动降级轻量浮窗".to_string()
                            }
                        } else if ctx.is_editable_focus {
                            "Silent 5-guard in-place replacement".to_string()
                        } else {
                            "Auto-fallback to popup on read-only".to_string()
                        },
                        "context",
                        110,
                    ),
                    ZH_CONVERT_PRESET_ID => (
                        has_han_chars,
                        if is_chinese_ui {
                            wf.name.clone()
                        } else {
                            "Offline Simp/Trad Replace".to_string()
                        },
                        if is_chinese_ui {
                            if ctx.is_editable_focus {
                                "OpenCC 离线词库静默原位简繁转换".to_string()
                            } else {
                                "OpenCC 离线词库预览简繁转换结果".to_string()
                            }
                        } else if ctx.is_editable_focus {
                            "Offline OpenCC in-place script conversion".to_string()
                        } else {
                            "Offline OpenCC script conversion preview".to_string()
                        },
                        "context",
                        103,
                    ),
                    "preset.clean_copy" => (
                        is_text_ctx,
                        if is_chinese_ui {
                            wf.name.clone()
                        } else {
                            "Clean Newlines & Copy".to_string()
                        },
                        if is_chinese_ui {
                            "合并 PDF/网页折行后复制".to_string()
                        } else {
                            "Join hard wraps and copy".to_string()
                        },
                        "context",
                        98,
                    ),
                    "preset.send_to_todo" => (
                        is_text_ctx || kind == ActionContextKind::SelectedFiles,
                        if is_chinese_ui {
                            wf.name.clone()
                        } else {
                            "Send Selection to To Do".to_string()
                        },
                        if kind == ActionContextKind::SelectedFiles {
                            if is_chinese_ui {
                                "带路径附件加入今日待办".to_string()
                            } else {
                                "Add task linked to selected file".to_string()
                            }
                        } else if is_chinese_ui {
                            "立即加入今日待办清单".to_string()
                        } else {
                            "Add to My Day tasks".to_string()
                        },
                        "context",
                        if kind == ActionContextKind::SelectedFiles {
                            92
                        } else {
                            90
                        },
                    ),
                    "preset.capture_ocr_copy" => (
                        matches!(
                            kind,
                            ActionContextKind::General | ActionContextKind::ClipboardImage
                        ),
                        if is_chinese_ui {
                            wf.name.clone()
                        } else {
                            "One-Step Region OCR".to_string()
                        },
                        if kind == ActionContextKind::ClipboardImage {
                            if is_chinese_ui {
                                "高精度提取屏幕文字".to_string()
                            } else {
                                "Extract text from screen".to_string()
                            }
                        } else if is_chinese_ui {
                            "框选即识别并自动复制".to_string()
                        } else {
                            "Select region and copy text".to_string()
                        },
                        if kind == ActionContextKind::General {
                            "tools"
                        } else {
                            "context"
                        },
                        if kind == ActionContextKind::ClipboardImage {
                            102
                        } else {
                            105
                        },
                    ),
                    "preset.capture_translate" => (
                        matches!(
                            kind,
                            ActionContextKind::General | ActionContextKind::ClipboardImage
                        ),
                        if is_chinese_ui {
                            wf.name.clone()
                        } else {
                            "One-Step Region Translate".to_string()
                        },
                        if kind == ActionContextKind::ClipboardImage {
                            if is_chinese_ui {
                                "截屏并自动覆盖双语译文".to_string()
                            } else {
                                "Capture and translate in-place".to_string()
                            }
                        } else if is_chinese_ui {
                            "框选即识别并翻译覆写".to_string()
                        } else {
                            "Select region and translate".to_string()
                        },
                        if kind == ActionContextKind::General {
                            "tools"
                        } else {
                            "context"
                        },
                        if kind == ActionContextKind::ClipboardImage {
                            98
                        } else {
                            100
                        },
                    ),
                    _ => (false, String::new(), String::new(), "context", 90),
                };
                if !matched {
                    continue;
                }
                chips.push(RecommendedActionChip {
                    action_id: wf.id.clone(),
                    label,
                    subtitle,
                    icon: if wf.icon.is_empty() {
                        "zap".to_string()
                    } else {
                        wf.icon.clone()
                    },
                    category: if wf_cat.is_empty() {
                        default_cat.to_string()
                    } else {
                        wf_cat.clone()
                    },
                    priority: prio,
                    builtin_id: String::new(),
                    workflow_category: wf_cat,
                });
                continue;
            }

            chips.push(RecommendedActionChip {
                action_id: wf.id.clone(),
                label: wf.name.clone(),
                subtitle: if wf.description.is_empty() {
                    if is_chinese_ui {
                        "自定义多模态动作流".to_string()
                    } else {
                        "Custom Action Flow".to_string()
                    }
                } else {
                    wf.description.clone()
                },
                icon: if wf.icon.is_empty() {
                    "zap".to_string()
                } else {
                    wf.icon.clone()
                },
                category: if wf_cat.is_empty() {
                    "workflow".to_string()
                } else {
                    wf_cat.clone()
                },
                priority: 75,
                builtin_id: String::new(),
                workflow_category: wf_cat,
            });
        }

        // 追加 4 项常用兜底工具（受 /superPanel/hiddenBuiltinIds 统一控制）
        if kind != ActionContextKind::General {
            let mut push_custom_builtin = |builtin_id: &str,
                                           action_id: &str,
                                           zh_label: &str,
                                           en_label: &str,
                                           zh_sub: &str,
                                           en_sub: &str,
                                           icon: &str,
                                           cat: &str,
                                           priority: i32| {
                if hidden.contains(builtin_id) {
                    return;
                }
                chips.push(RecommendedActionChip {
                    action_id: action_id.to_string(),
                    label: if is_chinese_ui {
                        zh_label.to_string()
                    } else {
                        en_label.to_string()
                    },
                    subtitle: if is_chinese_ui {
                        zh_sub.to_string()
                    } else {
                        en_sub.to_string()
                    },
                    icon: icon.to_string(),
                    category: cat.to_string(),
                    priority,
                    builtin_id: builtin_id.to_string(),
                    workflow_category: String::new(),
                });
            };
            push_custom_builtin(
                "sp.tool.screenshot",
                "builtin.screenshot",
                "屏幕截图",
                "Screenshot",
                "快速截屏与标注",
                "Capture screen region",
                "camera",
                "tools",
                60,
            );
            push_custom_builtin(
                "sp.tool.search",
                "builtin.toggle_search",
                "全局秒搜",
                "Global Search",
                "极速搜索文件与应用",
                "Search files and apps",
                "search",
                "tools",
                56,
            );
            push_custom_builtin(
                "sp.tool.clipboard",
                "builtin.clipboard_history",
                "历史剪贴板",
                "Clipboard History",
                "打开原生剪贴板面板",
                "Open clipboard panel",
                "clipboard-list",
                "tools",
                52,
            );
            push_custom_builtin(
                "sp.tool.todo",
                "builtin.open_todo",
                "待办清单 To Do",
                "Open To Do",
                "打开独立任务中心",
                "Open native To Do app",
                "check-square",
                "tools",
                50,
            );
        }

        let q = filter_query.trim().to_ascii_lowercase();
        let mut filtered: Vec<RecommendedActionChip> = chips
            .into_iter()
            .filter(|c| {
                q.is_empty()
                    || c.label.to_ascii_lowercase().contains(&q)
                    || c.subtitle.to_ascii_lowercase().contains(&q)
                    || c.action_id.to_ascii_lowercase().contains(&q)
                    || c.category.to_ascii_lowercase().contains(&q)
                    || c.workflow_category.to_ascii_lowercase().contains(&q)
            })
            .collect();
        filtered.sort_by_key(|a| std::cmp::Reverse(a.priority));
        filtered
    }

    /// 构造超级面板渲染完整 JSON 载荷（字段名对齐 `main`: `"id"` + `"contextPreview"`）。
    pub fn build_super_panel_payload(
        &self,
        ctx: &DetectedContextSnapshot,
        is_chinese_ui: bool,
        filter_query: &str,
    ) -> Value {
        let kind = classify_context(ctx);
        let (kind_str, badge, raw_preview) = match kind {
            ActionContextKind::SelectedText => (
                "selected_text",
                if is_chinese_ui {
                    "已选中文本".to_string()
                } else {
                    "Selected Text".to_string()
                },
                ctx.selected_text.trim().to_string(),
            ),
            ActionContextKind::UrlText => (
                "url_text",
                if is_chinese_ui {
                    "已识别网址".to_string()
                } else {
                    "Detected URL".to_string()
                },
                ctx.selected_text.trim().to_string(),
            ),
            ActionContextKind::CodeOrJsonText => (
                "code_text",
                if is_chinese_ui {
                    "代码 / JSON 片段".to_string()
                } else {
                    "Code / JSON".to_string()
                },
                ctx.selected_text.trim().to_string(),
            ),
            ActionContextKind::SelectedFiles => {
                let b = if is_chinese_ui {
                    format!("已选 {} 个文件", ctx.selected_files.len())
                } else {
                    format!("{} file(s) selected", ctx.selected_files.len())
                };
                let preview = ctx
                    .selected_files
                    .first()
                    .map(|p| {
                        Path::new(p)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| p.clone())
                    })
                    .unwrap_or_default();
                ("selected_files", b, preview)
            }
            ActionContextKind::ClipboardImage => (
                "clipboard_image",
                if is_chinese_ui {
                    "剪贴板图片".to_string()
                } else {
                    "Clipboard Image".to_string()
                },
                if is_chinese_ui {
                    "可直接悬浮贴图或提取文字".to_string()
                } else {
                    "Ready to pin or OCR".to_string()
                },
            ),
            ActionContextKind::General => (
                "general",
                if is_chinese_ui {
                    "快捷工具".to_string()
                } else {
                    "Quick Tools".to_string()
                },
                ctx.foreground_title.clone(),
            ),
        };
        let preview_line = truncate_preview_utf8(&raw_preview, 120);
        let chips = self.build_recommended_actions(ctx, is_chinese_ui, filter_query);
        let actions_json: Vec<Value> = chips
            .into_iter()
            .map(|c| {
                json!({
                    "id": c.action_id,
                    "builtinId": c.builtin_id,
                    "label": c.label,
                    "subtitle": c.subtitle,
                    "icon": c.icon,
                    "category": c.category,
                    "workflowCategory": c.workflow_category,
                    "priority": c.priority,
                })
            })
            .collect();
        json!({
            "contextKind": kind_str,
            "contextBadge": badge,
            "contextPreview": preview_line,
            "foregroundProcess": ctx.foreground_process,
            "isEditable": ctx.is_editable_focus,
            "cursorX": ctx.cursor_x,
            "cursorY": ctx.cursor_y,
            "actionsAuthoritative": true,
            "actions": actions_json,
        })
    }

    fn is_ui_language_chinese(&self) -> bool {
        let lang = self.config.get_or("/general/language", "auto".to_string());
        let ui_lang: UiLanguage = resolve_ui_language(&lang);
        ui_lang.is_chinese()
    }

    /// 构造 `workflow.getAll` 完整目录响应（1:1 对齐 `main:ActionPipelineEngine::buildCatalogJson`）。
    pub fn build_catalog_json(&self) -> Value {
        let items: Vec<Value> = self
            .list_all_workflows()
            .iter()
            .map(workflow_to_json)
            .collect();
        let interpreters: Vec<Value> = detect_installed_interpreters()
            .into_iter()
            .map(|interp| {
                json!({
                    "id": interp.id,
                    "label": interp.label,
                    "path": interp.path,
                    "available": interp.available,
                })
            })
            .collect();
        let is_zh = self.is_ui_language_chinese();
        json!({
            "items": items,
            "inputs": [
                "selected_text",
                "selected_files",
                "clipboard",
                "region_capture",
                "smart_auto"
            ],
            "steps": [
                "trim_text", "clean_newlines", "normalize_spaces", "normalize_punctuation",
                "strip_markdown", "dedupe_lines", "sort_lines",
                "to_uppercase", "to_lowercase", "to_camel_case", "to_snake_case",
                "to_pascal_case", "to_kebab_case", "to_constant_case",
                "json_format", "json_minify", "timestamp_convert", "word_count",
                "url_encode", "url_decode", "base64_encode", "base64_decode", "extract_urls",
                "regex_replace", "wrap_template",
                "zh_convert", "zh_to_traditional", "zh_to_simplified", "translate",
                "file_extract_paths", "file_extract_names", "file_sha256", "file_md5",
                "ocr", "ocr_extract", "ocr_vlm", "image_translate", "qr_decode",
                "image_copy", "image_save",
                "lua_inline", "external_script"
            ],
            "outputs": [
                "replace_inplace", "popup_translate", "open_translator", "copy_clipboard",
                "web_search", "pin_clipboard", "send_to_todo", "save_file", "toast", "silent"
            ],
            "mouseDragTriggers": RECOMMENDED_MOUSE_DRAG_TRIGGERS,
            "capabilities": self.get_capabilities_json(),
            "detectedInterpreters": interpreters,
            "superPanelBuiltins": self.build_super_panel_builtins_json(is_zh),
            "hiddenBuiltinIds": self.get_super_panel_hidden_builtin_ids(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use t3k_config::ConfigStore;

    use super::*;

    #[test]
    fn ui_language_resolution_uses_t3k_i18n_consistently() {
        let store = Arc::new(ConfigStore::new());
        let engine = ActionPipelineEngine::new(Arc::clone(&store));

        for tag in ["zh-CN", "zh-TW", "zh", "chs", "cht"] {
            store
                .set_value("/general/language", Value::String(tag.to_string()))
                .unwrap();
            assert!(
                engine.is_ui_language_chinese(),
                "tag {tag} should resolve to Chinese UI"
            );
        }

        for tag in ["en-US", "ja-JP", "ko-KR", "ar-SA", "de-DE"] {
            store
                .set_value("/general/language", Value::String(tag.to_string()))
                .unwrap();
            assert!(
                !engine.is_ui_language_chinese(),
                "tag {tag} should resolve to non-Chinese UI"
            );
        }
    }
}
