// ─────────────────────────────────────────────────────────────────────────────
// settings_system/plugins.rs — 模块管理与扩展中心工作台 (plugins)
// ─────────────────────────────────────────────────────────────────────────────

use std::rc::Rc;

use crate::filter_bar::{FacetBarMode, FacetDimensionSpec, FacetOptionSpec, FacetTone};
use super::*;

/// 15 个内置功能模块静态目录元信息（与 C++ plugins.getAll 返回合并，离线亦可完整浏览）
struct BuiltinModuleSpec {
    id: &'static str,
    page_id: Option<&'static str>,
    related_pages: &'static [(&'static str, &'static str)],
    domain: &'static str,
    name_zh: &'static str,
    desc_zh: &'static str,
    icon: &'static str,
}

const BUILTIN_MODULES: &[BuiltinModuleSpec] = &[
    // 域 1：效率捕捉与识字
    BuiltinModuleSpec {
        id: "capture",
        page_id: Some("capture"),
        related_pages: &[("history", "截图历史"), ("ocr", "识字与翻译")],
        domain: "capture",
        name_zh: "截图、贴图与录屏",
        desc_zh: "Direct2D 智能窗口吸附截图、多组置顶贴图、离线 OCR 与演播室录屏",
        icon: "camera",
    },
    BuiltinModuleSpec {
        id: "clipboard",
        page_id: Some("clipboard"),
        related_pages: &[],
        domain: "capture",
        name_zh: "历史剪贴板",
        desc_zh: "5000 条持久化剪贴板历史、顺序粘贴队列与隐私密码避让",
        icon: "clipboard-list",
    },
    BuiltinModuleSpec {
        id: "todo",
        page_id: Some("todo"),
        related_pages: &[],
        domain: "capture",
        name_zh: "待办清单 (To Do)",
        desc_zh: "纯原生本地持久化待办应用，支持任务栏独立固定与 Microsoft To Do 无损导入",
        icon: "square-check",
    },
    // 域 2：输入、手势与窗口掌控
    BuiltinModuleSpec {
        id: "gesture",
        page_id: Some("gesture"),
        related_pages: &[("hotcorner", "触发角与贴边")],
        domain: "input",
        name_zh: "鼠标手势与触发角",
        desc_zh: "分应用作用域手势、17 鼠标滚轮摇杆触发器与屏幕四角快捷触发",
        icon: "mouse",
    },
    BuiltinModuleSpec {
        id: "text_expander",
        page_id: Some("text_expander"),
        related_pages: &[],
        domain: "input",
        name_zh: "快捷短语",
        desc_zh: "自定义缩写自动展开、15 枚动态宏模板与密码管理器安全避让",
        icon: "text-cursor-input",
    },
    BuiltinModuleSpec {
        id: "window_manager",
        page_id: Some("window_manager"),
        related_pages: &[],
        domain: "input",
        name_zh: "窗口管理 (WindowKit)",
        desc_zh: "SnapZones 磁吸分屏、Workspaces 工作区快照、Quick Switch 切窗与置顶",
        icon: "layout-grid",
    },
    BuiltinModuleSpec {
        id: "keyboard_remapper",
        page_id: Some("keyboard_remapper"),
        related_pages: &[],
        domain: "input",
        name_zh: "键鼠映射",
        desc_zh: "分应用键盘改键、鼠标按键/侧键映射、CapsLock 超键层与多步宏",
        icon: "keyboard-remap",
    },
    // 域 3：全盘检索与文件增强
    BuiltinModuleSpec {
        id: "search",
        page_id: Some("search"),
        related_pages: &[],
        domain: "files",
        name_zh: "全局搜索",
        desc_zh: "NTFS MFT 全盘检索、正文搜索、拼音匹配与按需启停内存治理",
        icon: "search",
    },
    BuiltinModuleSpec {
        id: "dialog_enhancer",
        page_id: Some("dialog_enhancer"),
        related_pages: &[],
        domain: "files",
        name_zh: "对话框助手",
        desc_zh: "打开/保存对话框收藏导航条、内嵌即打即搜与分应用路径记忆",
        icon: "folder-symlink",
    },
    BuiltinModuleSpec {
        id: "file_locksmith",
        page_id: Some("file_locksmith"),
        related_pages: &[],
        domain: "files",
        name_zh: "文件占用解锁",
        desc_zh: "右键菜单快速定位并解除被进程锁定的文件或文件夹",
        icon: "lock-open",
    },
    BuiltinModuleSpec {
        id: "quick_look",
        page_id: None,
        related_pages: &[],
        domain: "files",
        name_zh: "空格快速预览 (QuickLook)",
        desc_zh: "在资源管理器、文件选择对话框与第三方文件管理器中按空格瞬间预览文档、代码与图像",
        icon: "eye",
    },
    BuiltinModuleSpec {
        id: "picasa_viewer",
        page_id: Some("picasa_viewer"),
        related_pages: &[],
        domain: "files",
        name_zh: "Picasa 看图器",
        desc_zh: "经典无边框悬浮看图体验，支持 41 种常见/RAW/HDR 图像格式",
        icon: "image",
    },
    // 域 4：演示呈现与远程护航
    BuiltinModuleSpec {
        id: "keycast",
        page_id: Some("keycast"),
        related_pages: &[],
        domain: "present",
        name_zh: "按键回显 (Keycast)",
        desc_zh: "演示、教学与录屏期间实时渲染机械键帽组合键 HUD",
        icon: "keyboard",
    },
    BuiltinModuleSpec {
        id: "spotlight",
        page_id: Some("spotlight"),
        related_pages: &[],
        domain: "present",
        name_zh: "聚光灯与鼠标特效",
        desc_zh: "双击 Ctrl 聚光灯/电影缩放、10 款点击水波纹与 9 款光标流光",
        icon: "sparkles",
    },
    BuiltinModuleSpec {
        id: "remote_boost",
        page_id: Some("remote_boost"),
        related_pages: &[],
        domain: "present",
        name_zh: "远程控制增强",
        desc_zh: "远控会话热键直通隧道、输入法净化与一键释放卡键急救",
        icon: "cast",
    },
];


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 模块管理工作台 (plugins) — 真实 5 态 + 动态外部扩展 + 搜索 + 权限元数据抽屉
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_plugins_page(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search_inp = self.get_or_create_input(
            "plg-search",
            &i18n::tr_zh_str("搜索模块名称、功能描述、权限或扩展 ID..."),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().trim().to_ascii_lowercase();

        // 建立后端 plugins_catalog 规范化索引
        let mut catalog_by_norm: HashMap<String, Value> = HashMap::new();
        for item in &self.plugins_catalog {
            if let Some(raw_id) = item.get("id").and_then(Value::as_str) {
                catalog_by_norm.insert(normalize_plugin_id(raw_id), item.clone());
            }
        }

        let builtin_ids: HashSet<&'static str> = BUILTIN_MODULES.iter().map(|m| m.id).collect();

        // 统一 5 态模块模型（兼容内置 15 项 + 任意动态外部扩展）
        struct ResolvedPluginRow {
            norm_id: String,
            rpc_id: String,
            domain: &'static str,
            name: String,
            desc: String,
            icon: &'static str,
            page_id: Option<&'static str>,
            related_pages: &'static [(&'static str, &'static str)],
            enabled: bool,
            /// "running" | "disabled" | "pendingRestart" | "failed" | "unavailable"
            state: &'static str,
            error_msg: String,
            file_name: String,
            version: String,
            abi_version: String,
            capabilities: Vec<String>,
            permissions: Vec<String>,
            is_external: bool,
        }

        let extract_row_meta = |norm_id: String,
                                fallback_rpc_id: String,
                                domain: &'static str,
                                fallback_name: &str,
                                fallback_desc: &str,
                                icon: &'static str,
                                page_id: Option<&'static str>,
                                related_pages: &'static [(&'static str, &'static str)],
                                is_external: bool,
                                raw: Option<&Value>,
                                active_set: &HashSet<String>|
         -> ResolvedPluginRow {
            let rpc_id = raw
                .and_then(|v| v.get("id").and_then(Value::as_str))
                .map(String::from)
                .unwrap_or(fallback_rpc_id);
            let enabled = raw
                .and_then(|v| v.get("enabled").and_then(Value::as_bool))
                .unwrap_or_else(|| active_set.contains(&norm_id));
            let available = raw
                .and_then(|v| v.get("available").and_then(Value::as_bool))
                .unwrap_or(true);
            let restart_req = raw
                .and_then(|v| v.get("restartRequired").and_then(Value::as_bool))
                .unwrap_or(false);
            let error_msg = raw
                .and_then(|v| v.get("error").or_else(|| v.get("lastError")).and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_string();
            let raw_status = raw
                .and_then(|v| v.get("status").or_else(|| v.get("state")).and_then(Value::as_str))
                .unwrap_or("");
            let state = if !available || raw_status.eq_ignore_ascii_case("unavailable") {
                "unavailable"
            } else if raw_status.eq_ignore_ascii_case("failed")
                || raw_status.eq_ignore_ascii_case("error")
                || !error_msg.is_empty()
            {
                "failed"
            } else if restart_req || raw_status.eq_ignore_ascii_case("pendingRestart") {
                "pendingRestart"
            } else if enabled {
                "running"
            } else {
                "disabled"
            };

            let name = if is_external {
                raw.and_then(|v| v.get("displayName").or_else(|| v.get("name")).and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(fallback_name)
                    .to_string()
            } else {
                fallback_name.to_string()
            };
            let desc = if is_external {
                raw.and_then(|v| v.get("description").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(fallback_desc)
                    .to_string()
            } else {
                fallback_desc.to_string()
            };
            let file_name = raw
                .and_then(|v| v.get("fileName").or_else(|| v.get("dllName")).and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let version = raw
                .and_then(|v| v.get("version").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let abi_version = raw
                .and_then(|v| v.get("abiVersion"))
                .map(|a| a.as_str().map(String::from).unwrap_or_else(|| a.to_string()))
                .unwrap_or_default();
            let read_str_list = |key: &str| -> Vec<String> {
                raw.and_then(|v| v.get(key).and_then(Value::as_array))
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default()
            };

            ResolvedPluginRow {
                norm_id,
                rpc_id,
                domain,
                name,
                desc,
                icon,
                page_id,
                related_pages,
                enabled,
                state,
                error_msg,
                file_name,
                version,
                abi_version,
                capabilities: read_str_list("capabilities"),
                permissions: read_str_list("permissions"),
                is_external,
            }
        };

        let mut all_rows: Vec<ResolvedPluginRow> = Vec::new();
        for spec in BUILTIN_MODULES {
            let raw = catalog_by_norm.get(spec.id);
            all_rows.push(extract_row_meta(
                spec.id.to_string(),
                spec.id.to_string(),
                spec.domain,
                &i18n::tr_zh_str(spec.name_zh),
                &i18n::tr_zh_str(spec.desc_zh),
                spec.icon,
                spec.page_id,
                spec.related_pages,
                false,
                raw,
                &self.active_plugins,
            ));
        }

        // 动态收集所有外部扩展（绝不丢弃非内置扩展！）
        let mut ext_ids: Vec<String> = catalog_by_norm
            .keys()
            .filter(|k| !builtin_ids.contains(k.as_str()))
            .cloned()
            .collect();
        ext_ids.sort();
        for ext_norm in ext_ids {
            if let Some(raw) = catalog_by_norm.get(&ext_norm) {
                let raw_id = raw.get("id").and_then(Value::as_str).unwrap_or(&ext_norm).to_string();
                all_rows.push(extract_row_meta(
                    ext_norm.clone(),
                    raw_id.clone(),
                    "external",
                    &raw_id,
                    &i18n::tr_zh_str("外部加载的第三方扩展模块"),
                    "boxes",
                    None,
                    &[],
                    true,
                    Some(raw),
                    &self.active_plugins,
                ));
            }
        }

        let total_count = all_rows.len();
        let enabled_count = all_rows.iter().filter(|r| r.enabled).count();
        let disabled_count = total_count.saturating_sub(enabled_count);
        let pending_restart_count = all_rows.iter().filter(|r| r.state == "pendingRestart").count();
        let error_count = all_rows
            .iter()
            .filter(|r| !r.error_msg.is_empty() || r.state == "error")
            .count();
        let any_pending_restart = self.plugins_restart_required || pending_restart_count > 0;

        let mut plugin_facet_ui = self.build_page_facet_bar(
            "plugins",
            vec![FacetDimensionSpec::new(
                "status",
                i18n::t_or("filterBar.dimStatus", "状态", "Status"),
                "all",
                self.plugins_filter,
                vec![
                    FacetOptionSpec::always("all", i18n::tr_zh("全部"), Some(total_count)),
                    FacetOptionSpec::alert(
                        "error",
                        i18n::t_or("filterBar.loadError", "加载异常", "Load error"),
                        error_count,
                        FacetTone::Danger,
                    ),
                    FacetOptionSpec::alert(
                        "pending_restart",
                        i18n::t_or("filterBar.pendingRestart", "待重启", "Restart required"),
                        pending_restart_count,
                        FacetTone::Warning,
                    ),
                    FacetOptionSpec::when_non_empty("enabled", i18n::tr_zh("已启用"), enabled_count),
                    FacetOptionSpec::when_non_empty("disabled", i18n::tr_zh("已停用"), disabled_count),
                ],
            )],
            FacetBarMode::ExceptionOnlyWithMenu,
            BTN_H_STANDARD,
            pal,
            cx,
            Rc::new(|_dim_id, val, this, _window, cx| {
                this.plugins_filter = match val.as_str() {
                    "enabled" => "enabled",
                    "disabled" => "disabled",
                    "pending_restart" => "pending_restart",
                    "error" => "error",
                    _ => "all",
                };
                cx.notify();
            }),
        );

        // QuickLook 9 项场景适配与右键预览入口芯片（fileDialog 默认 true，contextMenuPreview 默认 false）
        let ql_adapters: [(&str, String, bool); 9] = [
            ("fileDialog", i18n::tr_zh_str("文件选择对话框"), true),
            ("totalCommander", "Total Commander".to_string(), true),
            ("coodesker", i18n::tr_zh_str("酷呆桌面 (Coodesker)"), true),
            ("oneCommander", "OneCommander".to_string(), true),
            ("arke", "Arke".to_string(), true),
            ("directoryOpus", "Directory Opus 13".to_string(), true),
            ("xyplorer", "XYplorer".to_string(), true),
            ("desktop360", i18n::t_or_str("", "360 桌面助手", "360 Desktop"), true),
            ("contextMenuPreview", i18n::tr_zh_str("资源管理器右键菜单"), false),
        ];

        let mut domains: Vec<(&'static str, String)> = vec![
            ("capture", i18n::tr_zh_str("效率捕捉与识字")),
            ("input", i18n::tr_zh_str("输入、手势与窗口掌控")),
            ("files", i18n::tr_zh_str("全盘检索与文件增强")),
            ("present", i18n::tr_zh_str("演示呈现与远程护航")),
        ];
        if all_rows.iter().any(|r| r.is_external) {
            domains.push(("external", i18n::tr_zh_str("外部扩展")));
        }

        let mut root = v_flex()
            .gap(px(14.0))
            // 顶部实时搜索 + 极简「筛选」Portal 下拉 + 刷新目录（异常/待重启自动高亮浮现）
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .max_w(px(460.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.0))
                                    .child(t3k_input(&search_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                            .when_some(plugin_facet_ui.trigger.take(), |bar, el| bar.child(el)),
                    )
                    .child(
                        std_button("plg-refresh", i18n::tr_zh_str("刷新目录"), BTN_H_COMPACT)
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("plugins", cx);
                                this.toast_text = Some((i18n::tr_zh_str("已重新拉取模块与扩展运行状态"), false));
                                cx.notify();
                            })),
                    ),
            )
            // 按需浮现的异常诊断与当前激活筛选条（常态健康无筛选时 0 像素隐身）
            .when_some(plugin_facet_ui.signal_strip.take(), |col, el| col.child(el))
            // 待重启提示条
            .when(any_pending_restart, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(R_CARD))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x22 } else { 0x16 }))
                        .border_1()
                        .border_color(hex_alpha(0xF59E0B, 0x70))
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 15.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh_str("部分底层模块启停变更将在重启 Tools3000 后完全释放或挂载。")),
                                ),
                        )
                        .child(
                            std_button("plg-restart-now", i18n::tr_zh_str("立即重启 Tools3000"), BTN_H_COMPACT)
                                .primary()
                                .icon(t3k_btn_icon("power"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "app.restart",
                                        json!({}),
                                        i18n::tr_zh_str("正在重启 Tools3000 以应用模块变更..."),
                                        cx,
                                    );
                                })),
                        ),
                )
            });

        let show_tech_meta = matches!(self.view_mode, SettingsViewMode::Advanced);
        let ql_adapters_open = self
            .ui_flags
            .get("plg_ql_adapters_open")
            .copied()
            .unwrap_or(false);
        let ql_enabled_cnt = ql_adapters
            .iter()
            .filter(|(k, _, default_on)| {
                self.quicklook_adapters
                    .get(*k)
                    .and_then(Value::as_bool)
                    .unwrap_or(*default_on)
            })
            .count();

        let mut matched_any = false;
        for (dom_id, dom_title) in domains {
            let rows: Vec<&ResolvedPluginRow> = all_rows
                .iter()
                .filter(|r| r.domain == dom_id)
                .filter(|r| match self.plugins_filter {
                    "enabled" => r.enabled,
                    "disabled" => !r.enabled,
                    "pending_restart" => r.state == "pendingRestart",
                    "error" => !r.error_msg.is_empty() || r.state == "error",
                    _ => true,
                })
                .filter(|r| {
                    if query.is_empty() {
                        return true;
                    }
                    r.name.to_ascii_lowercase().contains(&query)
                        || r.desc.to_ascii_lowercase().contains(&query)
                        || r.norm_id.to_ascii_lowercase().contains(&query)
                        || r.rpc_id.to_ascii_lowercase().contains(&query)
                        || tools3000_settings_model::page_search_aliases(&r.norm_id)
                            .to_ascii_lowercase()
                            .contains(&query)
                        || r.file_name.to_ascii_lowercase().contains(&query)
                        || r.permissions
                            .iter()
                            .any(|p| p.to_ascii_lowercase().contains(&query))
                        || r.capabilities
                            .iter()
                            .any(|c| c.to_ascii_lowercase().contains(&query))
                        || r.related_pages.iter().any(|(pid, lbl)| {
                            pid.to_ascii_lowercase().contains(&query)
                                || lbl.to_ascii_lowercase().contains(&query)
                        })
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            matched_any = true;

            root = root
                .child(section_heading(format!("{dom_title} ({})", rows.len()), pal).text_start_dir())
                .child(
                    elevated_card(pal)
                        .overflow_hidden()
                        .children(rows.into_iter().enumerate().map(|(idx, row)| {
                            let norm_id = row.norm_id.clone();
                            let rpc_id = row.rpc_id.clone();
                            let name_for_toast = row.name.clone();
                            let name_for_cfg_tip = row.name.clone();
                            let row_enabled = row.enabled;
                            let meta_key = format!("plg_meta:{}", row.norm_id);
                            let meta_open = self.ui_flags.get(&meta_key).copied().unwrap_or(false);
                            let has_meta = !row.file_name.is_empty()
                                || !row.version.is_empty()
                                || !row.abi_version.is_empty()
                                || !row.capabilities.is_empty()
                                || !row.permissions.is_empty()
                                || row.is_external;

                            let (st_label, st_col) = match row.state {
                                "running" => (i18n::tr_zh_str("运行中"), pal.success),
                                "pendingRestart" => (i18n::tr_zh_str("待重启生效"), pal.warning),
                                "failed" => (i18n::tr_zh_str("加载失败"), pal.danger),
                                "unavailable" => (i18n::tr_zh_str("当前不可用"), pal.text_muted),
                                _ => (i18n::tr_zh_str("已停用"), pal.text_muted),
                            };
                            let switch_disabled = row.state == "unavailable";

                            v_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(12.0))
                                .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                .gap(px(9.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(12.0))
                                                .items_center()
                                                // 对标 WebView2 模块页微雕方盒图标底（消除大号裸染高饱和视觉压迫）
                                                .child(
                                                    div()
                                                        .size(px(36.0))
                                                        .rounded(px(9.0))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .bg(if row.enabled {
                                                            pal.surface_elevated
                                                        } else {
                                                            pal.control_track
                                                        })
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .child(lucide_svg(row.icon, 18.0).text_color(
                                                            if row.enabled {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_dir()
                                                                .min_w_0()
                                                                .gap(px(7.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(truncated_text_with_tooltip(
                                                                    SharedString::from(format!(
                                                                        "plg-name-{}",
                                                                        row.norm_id
                                                                    )),
                                                                    row.name.clone(),
                                                                    13.2,
                                                                    FontWeight::SEMIBOLD,
                                                                    if row.enabled {
                                                                        pal.text_primary
                                                                    } else {
                                                                        pal.text_secondary
                                                                    },
                                                                ))
                                                                .child(status_pill(st_col, st_label, pal))
                                                                .when(row.is_external, |r| {
                                                                    r.child(status_pill(pal.accent, i18n::tr_zh_str("外部扩展"), pal))
                                                                }),
                                                        )
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "plg-desc-{}",
                                                                    row.norm_id
                                                                )),
                                                                row.desc.clone(),
                                                                12.0,
                                                                FontWeight::MEDIUM,
                                                                pal.text_muted,
                                                            )
                                                            .w_full(),
                                                        )
                                                        .when(!row.related_pages.is_empty(), |col| {
                                                            col.child(
                                                                h_dir()
                                                                    .min_w_0()
                                                                    .pt(px(2.0))
                                                                    .gap(px(5.0))
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .child(
                                                                        div()
                                                                            .flex_shrink_0()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .text_color(pal.text_muted)
                                                                            .child(i18n::tr_zh_str("关联页面：")),
                                                                    )
                                                                    .children(row.related_pages.iter().map(
                                                                        |(sub_pid, sub_lbl)| {
                                                                            let target_pid = (*sub_pid).to_string();
                                                                            let mod_name_rel = row.name.clone();
                                                                            h_dir()
                                                                                .id(SharedString::from(format!(
                                                                                    "plg-rel-{}-{}",
                                                                                    row.norm_id, sub_pid
                                                                                )))
                                                                                .flex_shrink_0()
                                                                                .px(px(8.5))
                                                                                .py(px(1.5))
                                                                                .rounded(px(999.0))
                                                                                .bg(if row_enabled {
                                                                                    pal.surface_elevated
                                                                                } else {
                                                                                    pal.control_track
                                                                                })
                                                                                .border_1()
                                                                                .border_color(pal.border_hairline)
                                                                                .gap(px(3.0))
                                                                                .items_center()
                                                                                .when(row_enabled, |el| {
                                                                                    el.cursor_pointer().hover(move |s| {
                                                                                        s.border_color(pal.accent)
                                                                                            .text_color(pal.accent_text)
                                                                                    })
                                                                                })
                                                                                .when(!row_enabled, |el| {
                                                                                    el.opacity(0.55)
                                                                                        .tooltip(|w, cx| {
                                                                                            Tooltip::new(i18n::tr_zh_str("请先启用此模块后再访问关联页面"))
                                                                                                .build(w, cx)
                                                                                        })
                                                                                })
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(if row_enabled {
                                                                                    pal.text_secondary
                                                                                } else {
                                                                                    pal.text_muted
                                                                                })
                                                                                .child(i18n::tr_zh(sub_lbl))
                                                                                .child(
                                                                                    lucide_svg("arrow-up-right", 10.5)
                                                                                        .text_color(pal.text_muted),
                                                                                )
                                                                                .on_click(cx.listener(
                                                                                    move |this, _, _, cx| {
                                                                                        if !row_enabled {
                                                                                            this.toast_text = Some((
                                                                                                i18n::tr_zh_fmt_str("请先启用「{{mod_name_rel}}」模块后再访问关联页面", &[("mod_name_rel", &mod_name_rel.to_string())]),
                                                                                                true,
                                                                                            ));
                                                                                            cx.notify();
                                                                                            return;
                                                                                        }
                                                                                        this.navigate(
                                                                                            &target_pid,
                                                                                            None,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                ))
                                                                        },
                                                                    )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .when_some(row.page_id, |r, pid| {
                                                    if row_enabled {
                                                        r.child(
                                                            std_button(
                                                                SharedString::from(format!("plg-go-{}", row.norm_id)),
                                                                i18n::tr_zh_str("进入配置"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("sliders-horizontal"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.navigate(pid, None, cx);
                                                            })),
                                                        )
                                                    } else {
                                                        r.child(
                                                            h_dir()
                                                                .id(SharedString::from(format!(
                                                                    "plg-go-dis-{}",
                                                                    row.norm_id
                                                                )))
                                                                .h(crate::typography::spx(BTN_H_COMPACT))
                                                                .px(crate::typography::spx(10.0))
                                                                .rounded(px(R_CONTROL))
                                                                .bg(pal.control_track)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .gap(px(5.0))
                                                                .items_center()
                                                                .flex_shrink_0()
                                                                .opacity(0.55)
                                                                .tooltip(|w, cx| {
                                                                    Tooltip::new(i18n::tr_zh_str("请先启用此模块")).build(w, cx)
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("请先启用「{{name_for_cfg_tip}}」模块", &[("name_for_cfg_tip", &name_for_cfg_tip.to_string())]),
                                                                        true,
                                                                    ));
                                                                    cx.notify();
                                                                }))
                                                                .child(
                                                                    lucide_svg("sliders-horizontal", 13.0)
                                                                        .text_color(pal.text_muted),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .child(i18n::tr_zh_str("进入配置")),
                                                                ),
                                                        )
                                                    }
                                                })
                                                .when(show_tech_meta && has_meta, |r| {
                                                    let mk = meta_key.clone();
                                                    r.child(
                                                        std_button(
                                                            SharedString::from(format!("plg-meta-btn-{}", row.norm_id)),
                                                            if meta_open { i18n::tr_zh_str("收起详情") } else { i18n::tr_zh_str("元数据") },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .ghost()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon("info"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let cur = this.ui_flags.get(&mk).copied().unwrap_or(false);
                                                            this.ui_flags.insert(mk.clone(), !cur);
                                                            cx.notify();
                                                        })),
                                                    )
                                                })
                                                .child(
                                                    Switch::new(SharedString::from(format!("plg-sw-{}", row.norm_id)))
                                                        .small()
                                                        .checked(row.enabled)
                                                        .disabled(switch_disabled)
                                                        .on_change(cx.listener(move |this, next_en, _, cx| {
                                                            if *next_en {
                                                                this.active_plugins.insert(norm_id.clone());
                                                            } else {
                                                                this.active_plugins.remove(&norm_id);
                                                            }
                                                            this.invoke_host_action_and_refresh(
                                                                "plugins.setEnabled",
                                                                json!({ "id": rpc_id, "enabled": *next_en }),
                                                                if *next_en {
                                                                    i18n::tr_zh_fmt_str("已启用「{{name_for_toast}}」模块", &[("name_for_toast", &name_for_toast.to_string())])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("已停用「{{name_for_toast}}」模块", &[("name_for_toast", &name_for_toast.to_string())])
                                                                },
                                                                "plugins",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                                // 加载失败诊断告警条
                                .when(!row.error_msg.is_empty(), |col| {
                                    col.child(
                                        h_dir()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(hex_alpha(0xEF4444, if pal.dark { 0x22 } else { 0x12 }))
                                            .border_1()
                                            .border_color(hex_alpha(0xEF4444, 0x70))
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("circle-alert", 13.5).text_color(pal.danger))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.danger)
                                                    .child(i18n::tr_zh_fmt_str("模块异常诊断：{{time}}", &[("time", &row.error_msg.to_string())])),
                                            ),
                                    )
                                })
                                // QuickLook 场景适配与右键预览入口芯片（默认折叠为单行摘要条，按需点击展开）
                                .when(row.norm_id == "quick_look", |col| {
                                    let wheel_navigates = self.quicklook_image_wheel_navigates;
                                    let nav_keys = self.quicklook_navigation_keys.clone();
                                    let zoom_keys = self.quicklook_zoom_keys.clone();
                                    let count_lbl = fmt_bilingual(
                                        "{{enabled}}/{{total}} 已启用",
                                        "{{enabled}}/{{total}} active",
                                        &[
                                            ("enabled", &ql_enabled_cnt.to_string()),
                                            ("total", &ql_adapters.len().to_string()),
                                        ],
                                    );
                                    col.child(
                                        v_flex()
                                            .when(is_rtl(), |d| d.pr(px(42.0)))
                                            .when(!is_rtl(), |d| d.pl(px(42.0)))
                                            .gap(px(6.0))
                                            .child(
                                                h_dir()
                                                    .id("ql-adapters-toggle")
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(if ql_adapters_open {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let cur = this
                                                            .ui_flags
                                                            .get("plg_ql_adapters_open")
                                                            .copied()
                                                            .unwrap_or(false);
                                                        this.ui_flags.insert("plg_ql_adapters_open".into(), !cur);
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(6.5))
                                                            .items_center()
                                                            .child(lucide_svg("sliders-horizontal", 13.0).text_color(pal.text_secondary))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .child(fmt_bilingual(
                                                                        "支持场景与适配 ({{total}})",
                                                                        "Supported Adapters ({{total}})",
                                                                        &[("total", &ql_adapters.len().to_string())],
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(status_pill(
                                                                if row_enabled { pal.text_secondary } else { pal.text_muted },
                                                                count_lbl,
                                                                pal,
                                                            ))
                                                            .child(
                                                                lucide_svg(
                                                                    if ql_adapters_open { "chevron-up" } else { "chevron-down" },
                                                                    13.5,
                                                                )
                                                                .text_color(pal.text_muted),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                crate::ui_primitives::neutral_checkbox_tile(
                                                    SharedString::from("ql-image-wheel-nav"),
                                                    SharedString::from(i18n::t_or_str("", "图片滚轮切换文件（Ctrl+滚轮缩放）", "Image wheel navigates files (Ctrl+wheel zooms)")),
                                                    row_enabled && wheel_navigates,
                                                    !row_enabled,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !row_enabled { return; }
                                                    this.quicklook_image_wheel_navigates = !wheel_navigates;
                                                    this.invoke_host_action_and_refresh(
                                                        "quicklook.updateSettings",
                                                        json!({ "imageWheelNavigates": !wheel_navigates }),
                                                        i18n::t_or_str("", "已更新 QuickLook 滚轮设置", "Updated QuickLook wheel setting"),
                                                        "plugins",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                v_flex().gap(px(4.0))
                                                    .children([
                                                        ("navigationKeys", i18n::t_or_str("", "图片切换快捷键", "Image navigation keys"),
                                                         nav_keys, vec![("default", i18n::t_or_str("", "默认", "Default")), ("left_right", "← / →".into()), ("up_down", "↑ / ↓".into()), ("page_keys", "PgUp / PgDn".into()), ("a_d", "A / D".into()), ("j_k", "J / K".into())]),
                                                        ("zoomKeys", i18n::t_or_str("", "图片缩小 / 放大快捷键", "Image zoom out / in keys"),
                                                         zoom_keys, vec![("default", i18n::t_or_str("", "默认", "Default")), ("brackets", "[ / ]".into()), ("f7_f8", "F7 / F8".into())]),
                                                    ].into_iter().map(|(field, label, selected, choices)| {
                                                        v_flex().gap(px(4.0))
                                                            .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_secondary).child(label))
                                                            .child(h_dir().gap(px(5.0)).flex_wrap().children(
                                                                choices.into_iter().map(|(value, label)| {
                                                                    crate::ui_primitives::neutral_checkbox_tile(
                                                                        SharedString::from(format!("ql-{field}-{value}")),
                                                                        SharedString::from(label),
                                                                        row_enabled && selected == value,
                                                                        !row_enabled,
                                                                        pal,
                                                                    ).on_click(cx.listener(move |this, _, _, cx| {
                                                                        if !row_enabled { return; }
                                                                        if field == "navigationKeys" {
                                                                            this.quicklook_navigation_keys = value.to_owned();
                                                                        } else {
                                                                            this.quicklook_zoom_keys = value.to_owned();
                                                                        }
                                                                        this.invoke_host_action_and_refresh(
                                                                            "quicklook.updateSettings",
                                                                            json!({ (field): value }),
                                                                            i18n::t_or_str("", "已更新 QuickLook 快捷键", "Updated QuickLook keyboard preference"),
                                                                            "plugins", cx,
                                                                        );
                                                                    }))
                                                                })
                                                            ))
                                                    })),
                                            )
                                            .when(ql_adapters_open && !row_enabled, |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(lucide_svg("info", 12.5).text_color(pal.text_muted))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("QuickLook 模块已停用，以下场景适配与右键预览入口暂不生效；请先启用模块。")),
                                                        ),
                                                )
                                            })
                                            .when(ql_adapters_open, |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .children(ql_adapters.iter().map(|(k, lbl, default_on)| {
                                                            let on = self
                                                                .quicklook_adapters
                                                                .get(*k)
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(*default_on);
                                                            let k_str = (*k).to_string();
                                                            let lbl_str = lbl.clone();
                                                            crate::ui_primitives::neutral_checkbox_tile(
                                                                SharedString::from(format!("ql-ad-{k}")),
                                                                SharedString::from(lbl.clone()),
                                                                row_enabled && on,
                                                                !row_enabled,
                                                                pal,
                                                            )
                                                            .when(!row_enabled, |el| {
                                                                el.tooltip(|w, cx| {
                                                                        Tooltip::new(
                                                                            i18n::tr_zh_str("QuickLook 模块已停用，请先启用模块后再调整适配器"),
                                                                        )
                                                                        .build(w, cx)
                                                                    })
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                if !row_enabled {
                                                                    this.toast_text = Some((
                                                                        i18n::tr_zh_str("请先启用「空格快速预览 (QuickLook)」模块"),
                                                                        true,
                                                                    ));
                                                                    cx.notify();
                                                                    return;
                                                                }
                                                                let next_val = !on;
                                                                if let Some(obj) = this.quicklook_adapters.as_object_mut() {
                                                                    obj.insert(k_str.clone(), json!(next_val));
                                                                } else {
                                                                    this.quicklook_adapters =
                                                                        json!({ k_str.clone(): next_val });
                                                                }
                                                                this.invoke_host_action_and_refresh(
                                                                    "quicklook.updateSettings",
                                                                    json!({ "adapters": { k_str.clone(): next_val } }),
                                                                    i18n::tr_zh_fmt_str("{{v1}} QuickLook 适配：{{lbl_str}}", &[("v1", &(if next_val { i18n::tr_zh_str("已启用") } else { i18n::tr_zh_str("已关闭") }).to_string()), ("lbl_str", &lbl_str.to_string())]),
                                                                    "plugins",
                                                                    cx,
                                                                );
                                                            }))
                                                        })),
                                                )
                                            }),
                                    )
                                })
                                // 可折叠技术元数据与权限抽屉（Simple 模式默认隐藏）
                                .when(show_tech_meta && meta_open && has_meta, |col| {
                                    let mut kv_chips: Vec<String> = Vec::new();
                                    kv_chips.push(format!("ID: {}", row.rpc_id));
                                    if !row.file_name.is_empty() {
                                        kv_chips.push(i18n::tr_zh_fmt_str("文件: {{name}}", &[("name", &row.file_name.to_string())]));
                                    }
                                    if !row.version.is_empty() {
                                        kv_chips.push(i18n::tr_zh_fmt_str("版本: {{v1}}", &[("v1", &row.version.to_string())]));
                                    }
                                    if !row.abi_version.is_empty() {
                                        kv_chips.push(format!("ABI: {}", row.abi_version));
                                    }
                                    col.child(
                                        v_flex()
                                            .ml(px(42.0))
                                            .p(px(10.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(6.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .children(kv_chips.into_iter().map(|kv| {
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(2.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_family(cached_mono_font_family())
                                                            .text_color(pal.text_secondary)
                                                            .child(kv)
                                                    })),
                                            )
                                            .when(!row.capabilities.is_empty(), |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("提供能力：")),
                                                        )
                                                        .children(row.capabilities.iter().map(|cap| {
                                                            status_pill(pal.accent, cap.clone(), pal)
                                                        })),
                                                )
                                            })
                                            .when(!row.permissions.is_empty(), |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("声明权限：")),
                                                        )
                                                        .children(row.permissions.iter().map(|perm| {
                                                            status_pill(pal.warning, perm.clone(), pal)
                                                        })),
                                                )
                                            }),
                                    )
                                })
                        })),
                );
        }

        if !matched_any {
            if plugin_facet_ui.plan.active_filter_count > 0 && query.is_empty() {
                root = root.child(plugin_facet_ui.render_empty_banner(pal));
            } else {
                root = root.child(
                    elevated_card(pal)
                        .p(px(28.0))
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("未找到符合筛选条件的功能模块或扩展")),
                        ),
                );
            }
        }

        root
    }

}
