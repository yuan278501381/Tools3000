// ─────────────────────────────────────────────────────────────────────────────
// settings_control/builtin_commands.rs — 60 项内置命令目录映射与交互式命令选择器
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

// ═════════════════════════════════════════════════════════════════════════════
// 1. 通用工具函数（零 Emoji、路径归一化、时间格式化、对比度计算、命令反查）
// ═════════════════════════════════════════════════════════════════════════════

/// 内置命令编号合法上限（严格 1:1 对齐 BuiltinCommandBus.h 0..=62，共 63 项）
pub(super) const MAX_BUILTIN_COMMAND_ID: i64 = 62;

/// #59 一步框选 OCR 并静默复制到剪贴板补充规格（兼容 settings_model/catalog.rs 尚未同步前的平滑展示，同步后自动去重）
const EXTRA_BUILTIN_CMD_OCR_SILENT_COPY: tools3000_settings_model::BuiltinCmdSpec =
    tools3000_settings_model::BuiltinCmdSpec {
        index: 59,
        group: BuiltinCmdGroup::Tools,
        label_zh: "",
        label_en: "One-Step Region OCR & Copy",
        keywords: "ocr copy clipboard silent capture region shizi fuzhi yibukuangxuan jianqieban",
        deprecated: false,
    };

/// 判定内置命令是否归属「截图与识字」专属高频语义分组
fn is_capture_ocr_builtin_command(index: usize) -> bool {
    matches!(index, 10 | 11 | 18 | 53 | 59 | 54 | 57 | 60 | 61)
}

/// 匹配附加内置命令 #59（避免与已同步的 catalog::BUILTIN_COMMANDS 重复）
fn matches_extra_ocr_silent_copy(query: &str, group_str: &str) -> bool {
    if BUILTIN_COMMANDS.len() > EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.index {
        return false;
    }
    let group_ok = matches!(group_str, "all" | "capture_ocr" | "tools");
    if !group_ok {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    EXTRA_BUILTIN_CMD_OCR_SILENT_COPY
        .label_zh
        .to_ascii_lowercase()
        .contains(&q)
        || EXTRA_BUILTIN_CMD_OCR_SILENT_COPY
            .label_en
            .to_ascii_lowercase()
            .contains(&q)
        || EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.keywords.contains(&q)
        || q == "59"
}

/// 全量 BuiltinCommand 多语言名称统一入口（覆盖 #53 一步框选 OCR 识字 与 #59 一步框选 OCR 并复制）
pub(super) fn builtin_command_label(idx: i64) -> String {
    if idx == 53 {
        return i18n::tr_zh_str("一步框选 OCR 识字");
    }
    if idx == 59 {
        return i18n::tr_zh_str("一步框选 OCR 并复制");
    }
    if idx >= 0 && (idx as usize) < BUILTIN_COMMANDS.len() {
        return i18n::t_or_str(
            "",
            catalog_builtin_command_label(idx as usize, true),
            catalog_builtin_command_label(idx as usize, false),
        );
    }
    i18n::tr_zh_str("未知内置命令")
}

/// 内置动作流预设兜底表（与 ActionPipelineEngine / workflows 页 preset.* ID 1:1 对齐）
pub(super) const FALLBACK_WORKFLOW_PRESETS: &[(&str, &str, &str)] = &[
    ("preset.translate_replace", "无弹窗原位翻译替换", "Silent In-Place Translate"),
    ("preset.clean_pdf_copy", "去除 PDF 换行并净化复制", "Clean PDF Linebreaks & Copy"),
    ("preset.capture_ocr_copy", "框选一步识字并复制", "Region OCR & Copy"),
    ("preset.capture_ocr_translate", "框选一步原位译图", "Region OCR & Translate"),
    ("preset.selection_to_todo", "选中内容一键转待办", "Selection to To Do"),
];

/// 根据内置命令编号与参数反查真实分屏布局名 (#39) 或工作区名 (#40)
pub(super) fn resolve_builtin_param_display(
    domains: &std::collections::HashMap<String, Value>,
    cmd_idx: i64,
    param: &str,
) -> String {
    let trimmed = param.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if cmd_idx == 39 {
        if let Some(arr) = domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
        {
            if let Some(found) = arr.iter().find(|l| {
                l.get("id")
                    .and_then(Value::as_str)
                    .map(|id| id == trimmed)
                    .unwrap_or(false)
            }) {
                if let Some(name) = found.get("name").and_then(Value::as_str) {
                    if !name.trim().is_empty() {
                        return name.trim().to_string();
                    }
                }
            }
        }
    } else if cmd_idx == 40 {
        if let Some(arr) = domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
        {
            if let Some(found) = arr.iter().find(|w| {
                w.get("id")
                    .and_then(Value::as_str)
                    .map(|id| id == trimmed)
                    .unwrap_or(false)
            }) {
                if let Some(name) = found.get("name").and_then(Value::as_str) {
                    if !name.trim().is_empty() {
                        return name.trim().to_string();
                    }
                }
            }
        }
    } else if cmd_idx == 55 {
        if let Some((_, zh, en)) = FALLBACK_WORKFLOW_PRESETS.iter().find(|(id, _, _)| *id == trimmed) {
            return i18n::t_or_str("", zh, en);
        }
    }
    trimmed.to_string()
}


impl SettingsAppView {
    /// 通用 57 项内置命令选择器（5 分类 + 实时中英/拼音搜索 + #39 布局 / #40 工作区 / #55 动作流联动）
    #[allow(clippy::too_many_arguments)]
    /// 返回当前实际可用的非废弃内置命令总数（过滤已下线历史编号，自动计入 #59 一步框选 OCR 并复制）
    pub(super) fn active_builtin_command_count() -> usize {
        BUILTIN_COMMANDS.iter().filter(|c| !c.deprecated).count()
            + usize::from(BUILTIN_COMMANDS.len() <= EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.index)
    }

    /// 按内置命令所属分组映射官方 Lucide 矢量图标名
    pub(super) fn builtin_command_group_icon(group: BuiltinCmdGroup) -> &'static str {
        match group {
            BuiltinCmdGroup::Window => "app-window",
            BuiltinCmdGroup::WindowKit => "layout-grid",
            BuiltinCmdGroup::Tools => "sparkles",
            BuiltinCmdGroup::Media => "volume-2",
            BuiltinCmdGroup::System => "monitor",
        }
    }

    /// 按具体内置命令语义精准映射官方 Lucide 矢量图标名（彻底告别误导性的固定闪电图标）
    pub(super) fn builtin_command_icon(index: usize) -> &'static str {
        match index {
            0 | 1 => "x",
            2 => "maximize-2",
            3 | 4 => "minimize-2",
            5 | 25 | 26 | 62 => "monitor",
            7 => "layers",
            8 => "lock",
            9 => "pause",
            10 | 60 => "camera",
            11 => "video",
            12 => "undo-2",
            13 | 18 => "pin",
            14 => "eye",
            15 => "globe",
            16 => "search",
            19 | 20 | 21 => "music",
            22 | 23 | 44 | 45 => "volume-2",
            24 | 46 => "volume-x",
            27 | 28 => "keyboard",
            29 | 30 => "sun",
            31 => "sparkles",
            32..=43 => "layout-grid",
            47 => "app-window",
            48 => "arrow-up",
            49 => "arrow-down",
            50 => "shield",
            51 | 54 | 58 => "globe",
            52 => "sparkles",
            53 | 59 | 61 => "scan-text",
            55 => "play",
            56 => "square-check",
            57 => "pencil",
            other => BUILTIN_COMMANDS
                .get(other)
                .map(|c| Self::builtin_command_group_icon(c.group))
                .unwrap_or("sparkles"),
        }
    }

    pub(super) fn render_builtin_command_picker(
        &mut self,
        prefix: &'static str,
        selected_idx: i64,
        param_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        target_cmd_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        auto_fill_name_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        auto_clear_desc_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        on_pick_direct: Option<Box<dyn Fn(&mut Self, usize, String, &mut Window, &mut Context<Self>) + 'static>>,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let total_active = Self::active_builtin_command_count();
        let search_key = format!("{prefix}-bcmd-search");
        let group_key = format!("{prefix}_bcmd_group");
        let search_inp = self.get_or_create_input(
            &search_key,
            &i18n::tr_zh_str("搜索内置功能（如 截图 / 锁屏 / 音量 / 下一曲 / 分屏）..."),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().to_string();
        let cur_group_str = self
            .ui_strings
            .get(&group_key)
            .cloned()
            .unwrap_or_else(|| "all".to_string());
        let group_opt = match cur_group_str.as_str() {
            "window" => Some(BuiltinCmdGroup::Window),
            "window_kit" => Some(BuiltinCmdGroup::WindowKit),
            "tools" => Some(BuiltinCmdGroup::Tools),
            "media" => Some(BuiltinCmdGroup::Media),
            "system" => Some(BuiltinCmdGroup::System),
            _ => None,
        };
        let mut filtered = filter_builtin_commands(&query, group_opt);
        if cur_group_str == "capture_ocr" {
            filtered.retain(|c| is_capture_ocr_builtin_command(c.index));
        }
        if matches_extra_ocr_silent_copy(&query, &cur_group_str) {
            if let Some(pos) = filtered.iter().position(|c| c.index == 53) {
                filtered.insert(pos + 1, &EXTRA_BUILTIN_CMD_OCR_SILENT_COPY);
            } else {
                filtered.push(&EXTRA_BUILTIN_CMD_OCR_SILENT_COPY);
            }
        }

        let all_bcmd_label = i18n::tr_zh_fmt_str("全部 ({{count}})", &[("count", &total_active.to_string())]);
        let group_tabs: [(&'static str, String); 7] = [
            ("all", all_bcmd_label),
            ("capture_ocr", i18n::tr_zh_str("截图与识字")),
            ("window", i18n::tr_zh_str("窗口与标签")),
            ("window_kit", i18n::tr_zh_str("窗口管理")),
            ("tools", i18n::tr_zh_str("效率工具")),
            ("media", i18n::tr_zh_str("媒体音量")),
            ("system", i18n::tr_zh_str("系统桌面")),
        ];

        let direct_cb = on_pick_direct.map(std::rc::Rc::new);

        // 布局列表 / 工作区列表（用于自动联动选择 param）
        let snap_layouts: Vec<(String, String)> = self
            .domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|l| {
                        let id = l.get("id").and_then(Value::as_str)?.trim();
                        if id.is_empty() || id == "template_none" {
                            return None;
                        }
                        let name = l
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(id)
                            .to_string();
                        Some((id.to_string(), name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let workspaces_list: Vec<(String, String)> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|w| {
                        let id = w.get("id").and_then(Value::as_str)?.trim();
                        if id.is_empty() {
                            return None;
                        }
                        let name = w
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| i18n::tr_zh_str("未命名工作区"));
                        Some((id.to_string(), name))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let workflows_list: Vec<(String, String)> = if !self.workflows_catalog.is_empty() {
            self.workflows_catalog
                .iter()
                .filter_map(|wf| {
                    let id = wf.get("id").and_then(Value::as_str)?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    let name = wf
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id)
                        .to_string();
                    Some((id.to_string(), name))
                })
                .collect()
        } else {
            FALLBACK_WORKFLOW_PRESETS
                .iter()
                .map(|(id, zh, en)| ((*id).to_string(), i18n::t_or_str("", zh, en)))
                .collect()
        };

        let cur_param_val = param_input
            .map(|p| p.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let open_flag_key = format!("{prefix}_bcmd_picker_open");
        let is_picker_open = self.ui_flags.get(&open_flag_key).copied().unwrap_or(false)
            || !query.trim().is_empty();
        let selected_spec = if selected_idx == EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.index as i64 {
            BUILTIN_COMMANDS
                .get(selected_idx as usize)
                .or(Some(&EXTRA_BUILTIN_CMD_OCR_SILENT_COPY))
        } else if selected_idx >= 0 {
            BUILTIN_COMMANDS.get(selected_idx as usize)
        } else {
            None
        };
        let selected_cmd_label: Option<String> = if selected_idx == 53 || selected_idx == 59 {
            Some(builtin_command_label(selected_idx))
        } else {
            selected_spec
                .map(|c| i18n::t_or_str("", c.label_zh, c.label_en))
                .or_else(|| {
                    if selected_idx >= 0 {
                        let lbl_zh = catalog_builtin_command_label(selected_idx as usize, true);
                        if lbl_zh.is_empty() {
                            None
                        } else {
                            let lbl_en = catalog_builtin_command_label(selected_idx as usize, false);
                            Some(i18n::t_or_str("", lbl_zh, lbl_en))
                        }
                    } else {
                        None
                    }
                })
        };
        let selected_icon = if selected_idx >= 0 {
            Self::builtin_command_icon(selected_idx as usize)
        } else {
            "sparkles"
        };
        let selected_group_label = if selected_idx >= 0 && is_capture_ocr_builtin_command(selected_idx as usize) {
            i18n::tr_zh_str("截图与识字")
        } else {
            selected_spec
                .map(|c| i18n::t_or_str("", c.group.label(true), c.group.label(false)))
                .unwrap_or_else(|| i18n::tr_zh_str("内置系统与效率能力"))
        };
        let open_key_btn = open_flag_key.clone();
        let close_key_grid = open_flag_key.clone();

        // 构造分组视图：看「全部」且未输入关键词时按「截图与识字」+ 5 大分类分组呈现，清晰易扫读；
        // 选单分类或搜索时直接呈现紧凑结果矩阵
        let show_grouped_headers = cur_group_str == "all" && query.trim().is_empty();
        let grouped_sections: Vec<(String, &'static str, Vec<&'static tools3000_settings_model::BuiltinCmdSpec>)> =
            if show_grouped_headers {
                let mut sections: Vec<(String, &'static str, Vec<&'static tools3000_settings_model::BuiltinCmdSpec>)> =
                    Vec::new();
                let capture_ocr_items: Vec<_> = filtered
                    .iter()
                    .copied()
                    .filter(|c| is_capture_ocr_builtin_command(c.index))
                    .collect();
                if !capture_ocr_items.is_empty() {
                    sections.push((
                        i18n::tr_zh_str("截图与识字"),
                        "scan-text",
                        capture_ocr_items,
                    ));
                }
                for g in BUILTIN_CMD_GROUP_ORDER {
                    let items: Vec<_> = filtered
                        .iter()
                        .copied()
                        .filter(|c| c.group == *g && !is_capture_ocr_builtin_command(c.index))
                        .collect();
                    if !items.is_empty() {
                        sections.push((
                            i18n::t_or_str("", g.label(true), g.label(false)),
                            Self::builtin_command_group_icon(*g),
                            items,
                        ));
                    }
                }
                sections
            } else {
                vec![(String::new(), "", filtered.clone())]
            };

        // 判定是否需要固定高度滚动视口（> 12 项或分组展示时定高 256px + 可视滚条；<= 12 项直接自适应零滚动）
        let need_scroll_box = filtered.len() > 12 || show_grouped_headers;

        let build_cmd_card = |cmd: &'static tools3000_settings_model::BuiltinCmdSpec,
                              t_inp: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
                              n_inp: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
                              d_inp: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
                              cb_opt: Option<std::rc::Rc<Box<dyn Fn(&mut Self, usize, String, &mut Window, &mut Context<Self>)>>>,
                              ck: String,
                              s_clear: gpui_kit::Entity<gpui_kit::component::input::InputState>,
                              cx: &mut Context<Self>| {
            let cid = cmd.index;
            let clbl = if cid == 53 || cid == 59 {
                builtin_command_label(cid as i64)
            } else {
                i18n::t_or_str("", cmd.label_zh, cmd.label_en)
            };
            let clbl_clk = clbl.clone();
            let cicon = Self::builtin_command_icon(cid);
            let active = selected_idx == cid as i64;
            let prev_sel = selected_idx;
            h_dir()
                .id(SharedString::from(format!("{prefix}-bcmd-{cid}")))
                .flex_1()
                .min_w_0()
                .h(px(34.0))
                .px(px(9.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(if active { pal.accent_border } else { pal.border_hairline })
                .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                .hover(move |s| {
                    s.bg(if active { pal.accent_soft } else { pal.wash })
                })
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(ti) = &t_inp {
                        ti.update(cx, |s, cx| s.set_value(cid.to_string(), window, cx));
                    }
                    if let Some(ni) = &n_inp {
                        let lbl_set = clbl_clk.clone();
                        ni.update(cx, |s, cx| s.set_value(lbl_set, window, cx));
                    }
                    // 切换至不同内置功能时自动清理残留的旧规则说明，避免出现“锁定屏幕 · 上一曲”错位
                    if cid as i64 != prev_sel {
                        if let Some(di) = &d_inp {
                            di.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                    }
                    if let Some(cb) = &cb_opt {
                        cb(this, cid, clbl_clk.clone(), window, cx);
                    }
                    s_clear.update(cx, |s, cx| s.set_value("", window, cx));
                    this.ui_flags.insert(ck.clone(), false);
                    cx.notify();
                }))
                .child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .gap(px(7.0))
                        .items_center()
                        .child(
                            lucide_svg(cicon, 13.5)
                                .flex_shrink_0()
                                .text_color(if active { pal.accent_text } else { pal.text_muted }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                .text_color(if active { pal.accent_text } else { pal.text_primary })
                                .child(clbl),
                        ),
                )
                .when(active, |r| {
                    r.child(
                        lucide_svg("check", 13.0)
                            .flex_shrink_0()
                            .text_color(pal.accent_text),
                    )
                })
        };

        // 将分组内容构建为 3 列紧凑行（每行显式 flex_shrink_0() 彻底消灭 Taffy 压缩截断！）
        let cols_per_row: usize = 3;
        let mut grid_blocks: Vec<AnyElement> = Vec::new();
        for (sec_title, sec_icon, items) in grouped_sections {
            let mut sec_col = v_flex().w_full().flex_shrink_0().gap(px(5.0));
            if !sec_title.is_empty() {
                sec_col = sec_col.child(
                    h_dir()
                        .flex_shrink_0()
                        .px(px(2.0))
                        .pt(px(2.0))
                        .gap(px(5.0))
                        .items_center()
                        .child(lucide_svg(sec_icon, 12.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(format!("{sec_title} ({})", items.len())),
                        ),
                );
            }
            for chunk in items.chunks(cols_per_row) {
                let mut row = h_dir().w_full().flex_shrink_0().gap(px(6.0)).items_center();
                for &cmd in chunk {
                    row = row.child(build_cmd_card(
                        cmd,
                        target_cmd_input.cloned(),
                        auto_fill_name_input.cloned(),
                        auto_clear_desc_input.cloned(),
                        direct_cb.clone(),
                        close_key_grid.clone(),
                        search_inp.clone(),
                        cx,
                    ));
                }
                // 末行不足 3 列时补透明占位，保持等宽网格严格齐整
                for _ in chunk.len()..cols_per_row {
                    row = row.child(div().flex_1().min_w_0());
                }
                sec_col = sec_col.child(row);
            }
            grid_blocks.push(sec_col.into_any_element());
        }

        v_flex()
            .gap(px(8.0))
            // 1. 当前已选功能摘要卡（真实语义图标 + 所属分类说明，彻底移除固定闪电与 #编号）
            .child(
                h_dir()
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(9.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(if selected_cmd_label.is_some() {
                        pal.accent_border
                    } else {
                        pal.border_subtle
                    })
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(selected_icon, 15.0).text_color(pal.accent_text)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(
                                                selected_cmd_label
                                                    .clone()
                                                    .unwrap_or_else(|| i18n::tr_zh_str("请选择要执行的内置功能")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .truncate()
                                            .child(if selected_cmd_label.is_some() {
                                                i18n::tr_zh_fmt_str("{{selected_group_label}} · 点击右侧可按分类或关键词快速更换", &[("selected_group_label", &format!("{}", selected_group_label))])
                                            } else {
                                                i18n::tr_zh_fmt_str("涵盖窗口控制、分屏工作区、截图 OCR、媒体音量与系统操作共 {{total_active}} 项", &[("total_active", &format!("{}", total_active))])
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("{prefix}-bcmd-toggle")),
                            if is_picker_open { i18n::tr_zh_str("收起列表") } else { i18n::tr_zh_str("选择 / 更换功能") },
                            BTN_H_COMPACT,
                        )
                        .when(!is_picker_open, |b| b.outline())
                        .when(is_picker_open, |b| b.ghost())
                        .icon(t3k_btn_icon(if is_picker_open { "chevron-up" } else { "chevron-down" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let cur = this.ui_flags.get(&open_key_btn).copied().unwrap_or(false);
                            this.ui_flags.insert(open_key_btn.clone(), !cur);
                            cx.notify();
                        })),
                    ),
            )
            // 2. 展开后的 3 列语义分组功能面板（定高 256px + 原生可视滚条 + flex_shrink_0，全部 49 项 100% 顺滑可达）
            .when(is_picker_open, |col| {
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(10.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(8.0))
                        .child(
                            v_flex()
                                .gap(px(7.0))
                                .child(t3k_input(&search_inp, BTN_H_STANDARD).cleanable(true))
                                .child(
                                    h_dir().child(
                                        segmented_track(pal)
                                            .flex_wrap()
                                            .children(group_tabs.iter().map(|(gid, glbl)| {
                                                let active = cur_group_str == *gid;
                                                let gk = group_key.clone();
                                                let next_g = (*gid).to_string();
                                                segmented_item(
                                                    SharedString::from(format!("{prefix}-bg-{gid}")),
                                                    glbl.clone(),
                                                    active,
                                                    23.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert(gk.clone(), next_g.clone());
                                                    cx.notify();
                                                }))
                                            })),
                                    ),
                                ),
                        )
                        .child(if filtered.is_empty() {
                            div()
                                .py(px(16.0))
                                .text_center()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("未匹配到内置功能，请尝试其他中文、英文或拼音关键词"))
                                .into_any_element()
                        } else if need_scroll_box {
                            // 严格遵循 GPUI 定高外壳 + size_full().overflow_y_scrollbar() 铁律，彻底杜绝截断与无滚条
                            div()
                                .w_full()
                                .h(px(256.0))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("{prefix}-bcmd-scroll")))
                                        .size_full()
                                        .overflow_y_scrollbar()
                                        .pr(px(12.0))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(10.0))
                                                .pb(px(4.0))
                                                .children(grid_blocks),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            v_flex()
                                .w_full()
                                .gap(px(8.0))
                                .children(grid_blocks)
                                .into_any_element()
                        }),
                )
            })
            // 选中「应用指定分屏布局」自动联动展示真实 SnapZones 布局列表
            .when(selected_idx == 39 && param_input.is_some(), |col| {
                let p_inp = param_input.cloned().unwrap();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_str("选择要应用的目标分屏布局")),
                        )
                        .child(if snap_layouts.is_empty() {
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("尚未加载到分屏布局，请先在「窗口管理」页配置"))
                                .into_any_element()
                        } else {
                            h_dir()
                                .gap(px(5.0))
                                .flex_wrap()
                                .children(snap_layouts.iter().enumerate().map(|(li, (lid, lname))| {
                                    let pi = p_inp.clone();
                                    let lid_v = lid.clone();
                                    let active = cur_param_val == *lid;
                                    selectable_chip(
                                        SharedString::from(format!("{prefix}-lay39-{li}")),
                                        lname.clone(),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        pi.update(cx, |s, cx| s.set_value(lid_v.clone(), window, cx));
                                        cx.notify();
                                    }))
                                }))
                                .into_any_element()
                        }),
                )
            })
            // 选中「启动指定工作区」自动联动展示真实 Workspaces 列表
            .when(selected_idx == 40 && param_input.is_some(), |col| {
                let p_inp = param_input.cloned().unwrap();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_str("选择要启动的目标工作区")),
                        )
                        .child(if workspaces_list.is_empty() {
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("当前暂无已保存的工作区，请先在「窗口管理 -> Workspaces」中创建或捕获"))
                                .into_any_element()
                        } else {
                            h_dir()
                                .gap(px(5.0))
                                .flex_wrap()
                                .children(workspaces_list.iter().enumerate().map(|(wi, (wid, wname))| {
                                    let pi = p_inp.clone();
                                    let wid_v = wid.clone();
                                    let active = cur_param_val == *wid;
                                    selectable_chip(
                                        SharedString::from(format!("{prefix}-ws40-{wi}")),
                                        wname.clone(),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        pi.update(cx, |s, cx| s.set_value(wid_v.clone(), window, cx));
                                        cx.notify();
                                    }))
                                }))
                                .into_any_element()
                        }),
                )
            })
            // 选中「执行自定义动作流」(#55) 自动联动展示真实动作流清单（同时支持手动输入自定义 ID）
            .when(selected_idx == 55 && param_input.is_some(), |col| {
                let p_inp = param_input.cloned().unwrap();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or_str(
                                    "",
                                    "选择要执行的动作流（或直接在下方输入动作流 ID）",
                                    "Select a workflow to execute (or enter a workflow ID below)",
                                )),
                        )
                        .child(
                            h_dir()
                                .gap(px(5.0))
                                .flex_wrap()
                                .children(workflows_list.iter().enumerate().map(|(wi, (wid, wname))| {
                                    let pi = p_inp.clone();
                                    let wid_v = wid.clone();
                                    let active = cur_param_val == *wid;
                                    selectable_chip(
                                        SharedString::from(format!("{prefix}-wf55-{wi}")),
                                        wname.clone(),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        pi.update(cx, |s, cx| s.set_value(wid_v.clone(), window, cx));
                                        cx.notify();
                                    }))
                                })),
                        ),
                )
            })
    }

}
