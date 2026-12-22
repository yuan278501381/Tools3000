// ─────────────────────────────────────────────────────────────────────────────
// settings_system/general.rs — 常规设置工作台（主题/引擎/文件管理器/语言包/隐私/全局排除）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 离线兜底的常见文件管理器目录（联机时全量以 C++ detected 响应为准）
const FALLBACK_FILE_MANAGERS: &[(&str, &str)] = &[
    ("explorer", "Windows 资源管理器"),
    ("totalcmd", "Total Commander"),
    ("dopus", "Directory Opus"),
    ("onecommander", "OneCommander"),
    ("files", "Files App"),
    ("qdir", "Q-Dir"),
    ("xyplorer", "XYplorer"),
    ("freecommander", "FreeCommander XE"),
];

/// 自定义语言包导出基准语种清单（全量 16 种官方语种）
const OFFICIAL_EXPORT_BASE_LANGS: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("pt-BR", "Português"),
    ("ru", "Русский"),
    ("it", "Italiano"),
    ("ar", "العربية"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
];


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 常规设置专属工作台 (general)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_general_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 消费本地异步 RPC 回调（不改 settings_view.rs）
        if let Some(res) = self.domains.remove("__fm_browse_draft") {
            if res.get("accepted").and_then(Value::as_bool).unwrap_or(false) {
                if let Some(exe) = res.get("exePath").and_then(Value::as_str).map(str::trim) {
                    if !exe.is_empty() {
                        let owned = exe.to_string();
                        let inp = self.get_or_create_input(
                            "fm-custom-exe",
                            &i18n::tr_zh_str("例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE"),
                            window,
                            cx,
                        );
                        inp.update(cx, |st, cx| st.set_value(owned.clone(), window, cx));
                        self.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                        self.toast_text = Some((i18n::tr_zh_fmt_str("已选取程序路径：{{owned}}，点击「保存并启用」生效", &[("owned", &format!("{}", owned))]), false));
                    }
                }
            }
        }
        if let Some(res) = self.domains.remove("__i18n_action_res") {
            let ok = res.get("success").and_then(Value::as_bool).unwrap_or(true);
            let canceled = res
                .get("cancelled")
                .or_else(|| res.get("canceled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !canceled {
                if ok {
                    if let Some(arr) = res.get("packs").and_then(Value::as_array) {
                        self.custom_lang_packs = arr.clone();
                    }
                    let msg = res
                        .get("message")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .or_else(|| {
                            res.get("packs")
                                .and_then(Value::as_array)
                                .map(|arr| i18n::tr_zh_fmt_str("已重载 {{count}} 个自定义语言包", &[("count", &format!("{}", arr.len()))]))
                        })
                        .or_else(|| {
                            res.get("path")
                                .and_then(Value::as_str)
                                .map(|p| i18n::tr_zh_fmt_str("语言包操作完成：{{p}}", &[("p", &format!("{}", p))]))
                        })
                        .unwrap_or_else(|| i18n::tr_zh_str("自定义语言包操作已完成"));
                    self.toast_text = Some((msg, false));
                    self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
                    self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                } else {
                    let err_list = res
                        .get("errors")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join("；")
                        })
                        .filter(|s| !s.is_empty());
                    let err = err_list
                        .or_else(|| res.get("error").and_then(Value::as_str).map(String::from))
                        .unwrap_or_else(|| i18n::tr_zh_str("语言包操作失败"));
                    self.toast_text = Some((err, true));
                }
            }
        }

        // 首次进入常规页若尚未拿到后端备份设置，经唯一通道 `_backup_settings` 补发一次
        if is_ipc_connected()
            && self.backup_settings_cached().is_none()
            && !self.ui_flags.get("backup_settings_requested").copied().unwrap_or(false)
        {
            self.ui_flags.insert("backup_settings_requested".into(), true);
            self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
        }

        let theme_cards = [
            ("system", i18n::tr_zh_str("跟随系统"), false, true),
            ("light", i18n::tr_zh_str("浅色模式"), false, false),
            ("dark", i18n::tr_zh_str("深色模式"), true, false),
        ];
        let canonical_accent = normalize_accent_id(&self.accent);
        let active_accent_label = i18n::tr_zh_str(find_accent_spec(canonical_accent).label_zh);
        let backdrop_cap = probe_backdrop_capabilities();

        let data_dir = self
            .domains
            .get("general")
            .and_then(|v| v.get("dataDirectory"))
            .and_then(Value::as_str)
            .or_else(|| self.system_info.get("dataDirectory").and_then(Value::as_str))
            .unwrap_or("%APPDATA%\\Tools3000")
            .to_string();
        let is_portable = self
            .system_info
            .get("isPortable")
            .and_then(Value::as_bool)
            .or_else(|| self.domains.get("general").and_then(|v| v.get("isPortable")).and_then(Value::as_bool))
            .unwrap_or(false);

        let is_simple = matches!(self.view_mode, SettingsViewMode::Simple);
        let open_fm = !is_simple || self.ui_flags.get("gen_simple_open_fm").copied().unwrap_or(false);
        let open_i18n = !is_simple || self.ui_flags.get("gen_simple_open_i18n").copied().unwrap_or(false);
        let open_engine = !is_simple || self.ui_flags.get("gen_simple_open_engine").copied().unwrap_or(false);
        let open_backup = !is_simple || self.ui_flags.get("gen_simple_open_backup").copied().unwrap_or(false);
        let open_privacy = !is_simple || self.ui_flags.get("gen_simple_open_privacy").copied().unwrap_or(false);
        let open_excl = !is_simple || self.ui_flags.get("gen_simple_open_excl").copied().unwrap_or(false);

        // 预先构建高阶工作台卡片，彻底避免闭包内重复借用 &mut self
        let fm_card_el = open_fm.then(|| self.render_file_manager_card(pal, is_narrow, window, cx).into_any_element());
        let i18n_card_el = open_i18n.then(|| self.render_custom_lang_packs_card(pal, is_narrow, cx).into_any_element());
        let engine_card_el = open_engine.then(|| {
            self.render_engine_and_data_dir_card(pal, is_portable, data_dir.clone(), cx)
                .into_any_element()
        });
        let backup_card_el = open_backup.then(|| self.render_cloud_backup_card(pal, is_narrow, cx).into_any_element());
        let privacy_card_el = open_privacy.then(|| self.render_privacy_transparency_card(pal, is_narrow, cx).into_any_element());
        let excl_card_el = open_excl.then(|| self.render_global_exclusions_card(pal, cx).into_any_element());

        // Simple 模式下用于折叠摘要行的实时状态文案
        let fm_summary = self
            .file_manager_config
            .pointer("/effective/displayName")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| i18n::tr_zh_fmt_str("当前：{{s}}", &[("s", &format!("{}", s))]))
            .unwrap_or_else(|| i18n::tr_zh_str("自动跟随系统默认"));
        let i18n_summary = i18n::tr_zh_fmt_str("已安装 {{count}} 个语言包", &[("count", &format!("{}", self.custom_lang_packs.len()))]);
        let engine_summary = format!(
            "{} · {}",
            if self.diag.warp_env_hint_applied {
                i18n::tr_zh_str("WARP 软渲染")
            } else {
                i18n::tr_zh_str("D3D11 硬件加速")
            },
            if is_portable { i18n::tr_zh_str("便携模式") } else { i18n::tr_zh_str("标准模式") }
        );
        let backup_summary = if self.backup_enabled {
            match self.backup_provider.as_str() {
                "webdav" => i18n::tr_zh_str("已启用 · WebDAV 网盘"),
                "s3" => i18n::tr_zh_str("已启用 · S3 对象存储"),
                _ => i18n::tr_zh_str("已启用 · 本地同步盘"),
            }
        } else {
            i18n::tr_zh_str("未启用云端同步")
        };
        let privacy_ping_on = self
            .privacy_ping_preview
            .get("anonymousPingEnabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("anonymousUpdatePing"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        let privacy_check_on = self
            .privacy_ping_preview
            .get("checkUpdatesEnabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("checkUpdates"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        let privacy_summary = if !privacy_check_on {
            i18n::tr_zh_str("离线零请求保护已生效")
        } else if !privacy_ping_on {
            i18n::tr_zh_str("匿名心跳已关闭 · 仅检查更新")
        } else {
            i18n::tr_zh_str("4 槽物理脱钩透明运行")
        };
        let excl_summary = i18n::tr_zh_fmt_str("{{count}} 个免打扰进程", &[("count", &format!("{}", self.global_exclusions.len()))]);
        let data_dir_quick = data_dir.clone();

        let mut page = v_flex()
            .gap(px(16.0))
            // 1. 外观与材质（中性主题预览卡 + 5 档表面材质 + 6 宝石强调色）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("外观与材质")),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("明暗模式、5 档表面材质与 6 款现代宝石强调色全域即时联动")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(theme_cards.into_iter().map(|(mid, label, is_dark, is_split)| {
                                let selected = self.theme_mode == mid;
                                let mode_id = mid.to_string();
                                let render_mini_pane = |dark_side: bool| {
                                    let frame_bg = if dark_side { rgb(0x0E1014) } else { rgb(0xF2F3F6) };
                                    let paper_bg = if dark_side { rgb(0x13151B) } else { rgb(0xFAFAFC) };
                                    let card_bg = if dark_side { rgb(0x1A1D25) } else { rgb(0xFFFFFF) };
                                    let line_col = if dark_side { rgb(0x3B4050) } else { rgb(0xD4D7DF) };
                                    h_flex()
                                        .flex_1()
                                        .h_full()
                                        .bg(frame_bg)
                                        .p(px(4.0))
                                        .gap(px(4.0))
                                        .child(
                                            v_flex()
                                                .w(px(20.0))
                                                .h_full()
                                                .pt(px(2.0))
                                                .gap(px(3.5))
                                                .child(div().w(px(14.0)).h(px(3.5)).rounded(px(1.5)).bg(pal.accent))
                                                .child(div().w(px(12.0)).h(px(2.5)).rounded(px(1.5)).bg(line_col))
                                                .child(div().w(px(10.0)).h(px(2.5)).rounded(px(1.5)).bg(line_col)),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .h_full()
                                                .rounded(px(4.0))
                                                .bg(paper_bg)
                                                .p(px(4.5))
                                                .gap(px(3.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(14.0))
                                                        .rounded(px(3.0))
                                                        .bg(card_bg)
                                                        .px(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .child(div().w(px(22.0)).h(px(3.5)).rounded(px(2.0)).bg(line_col)),
                                                )
                                                .child(div().w_full().flex_1().rounded(px(3.0)).bg(card_bg)),
                                        )
                                };

                                v_flex()
                                    .id(SharedString::from(format!("theme-card-{mid}")))
                                    .relative()
                                    .flex_1()
                                    .p(px(8.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(pal.surface_bg)
                                    .when(selected, |el| el.border(px(1.5)).border_color(pal.accent))
                                    .when(!selected, |el| {
                                        el.border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(move |s| s.border_color(pal.border_strong))
                                    })
                                    .gap(px(7.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.theme_mode = mode_id.clone();
                                        let dark = match mode_id.as_str() {
                                            "dark" => true,
                                            "light" => false,
                                            _ => detect_system_dark_mode(),
                                        };
                                        this.set_appearance(dark, this.accent.clone(), window, cx);
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "general.updateSettings",
                                                json!({ "theme": this.theme_mode }),
                                            );
                                        }
                                    }))
                                    .child(
                                        h_dir()
                                            .h(px(48.0))
                                            .w_full()
                                            .rounded(px(5.0))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .child(render_mini_pane(is_dark))
                                            .when(is_split, |r| r.child(render_mini_pane(true))),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(5.0))
                                            .when(selected, |r| {
                                                r.child(
                                                    div()
                                                        .size(px(14.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.accent)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(lucide_svg("check", 9.0).text_color(pal.on_accent)),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(if selected {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if selected {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(label),
                                            ),
                                    )
                            })),
                    )
                    .child(flat_divider(pal))
                    // ── 表面材质 5 档可视化选择（云母轻透 / 深层云母 / 磨砂亚克力 / 纯净瓷纸 / 护眼暖纸）──
                    .child(
                        v_flex()
                            .gap(px(9.0))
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("表面材质")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("全局同步至设置中心、搜索与 To Do 窗口")),
                                            ),
                                    )
                                    .child(status_pill(
                                        if backdrop_cap.supports_win11_backdrop {
                                            pal.success
                                        } else {
                                            pal.warning
                                        },
                                        if backdrop_cap.supports_win11_backdrop {
                                            i18n::tr_zh_fmt_str("Win11 硬件云母就绪 (Build {{v1}})", &[("v1", &format!("{}", backdrop_cap.windows_build))])
                                        } else {
                                            i18n::tr_zh_str("当前环境自动平滑降级为纯净瓷纸")
                                        },
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .children(MATERIAL_PRESETS.iter().map(|spec| {
                                        let active = self.surface_material == spec.material;
                                        let target_mat = spec.material;
                                        let mat_id = spec.id.to_string();
                                        let base_desc = spec.localized_desc();
                                        let tip_desc = if spec.requires_win11_dwm && !backdrop_cap.supports_win11_backdrop {
                                            i18n::tr_zh_fmt_str(
                                                "{{desc}}（{{summary}}）",
                                                &[
                                                    ("desc", &base_desc),
                                                    ("summary", &i18n::tr_zh_str(&backdrop_cap.summary_zh)),
                                                ],
                                            )
                                        } else {
                                            base_desc
                                        };
                                        // 数据驱动材质视觉小样条（单一事实源 `MATERIAL_PRESETS`，零枚举硬编码）
                                        let swatch = material_preview_swatch(spec, pal.dark, pal);

                                        v_flex()
                                            .id(SharedString::from(format!("mat-card-{}", spec.id)))
                                            .flex_1()
                                            .min_w(px(118.0))
                                            .p(px(7.5))
                                            .rounded(px(R_CARD))
                                            .cursor_pointer()
                                            .bg(pal.surface_bg)
                                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(pal.border_subtle)
                                                    .hover(move |s| s.border_color(pal.border_strong))
                                            })
                                            .gap(px(6.0))
                                            .tooltip(move |w, cx| Tooltip::new(tip_desc.clone()).build(w, cx))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_surface_material(target_mat, window, cx);
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "general.updateSettings",
                                                        json!({ "surfaceMaterial": mat_id }),
                                                    );
                                                }
                                            }))
                                            .child(swatch)
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(if active {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child(spec.localized_label()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(if active {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.control_track
                                                            })
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(spec.localized_short_tag()),
                                                    ),
                                            )
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("主题强调色")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = canonical_accent == spec.id;
                                        let aid_s = spec.id.to_string();
                                        let dot_color = crate::theme_bridge::calibrated_rgb(spec.swatch_hex);
                                        let tip_lbl = i18n::tr_zh(spec.label_zh);
                                        div()
                                            .id(SharedString::from(format!("accent-{}", spec.id)))
                                            .size(px(26.0))
                                            .rounded(px(99.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(active, |el| el.border_2().border_color(dot_color))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(gpui_kit::transparent_black())
                                                    .hover(move |s| s.border_color(pal.border_strong))
                                            })
                                            .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_appearance(this.dark, aid_s.clone(), window, cx);
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "general.updateSettings",
                                                        json!({ "accentColor": aid_s }),
                                                    );
                                                }
                                            }))
                                            .child(div().size(px(18.0)).rounded(px(99.0)).bg(dot_color))
                                    }))
                                    .child(
                                        div()
                                            .pl(px(6.0))
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(active_accent_label),
                                    ),
                            ),
                    ),
            );

        if is_simple {
            // Simple 模式：首屏聚焦外观与常用快捷入口，低频高阶工作台折叠为可按需展开的摘要行
            let rows: Vec<(
                &'static str,
                &'static str,
                String,
                String,
                bool,
                Option<gpui_kit::AnyElement>,
            )> = vec![
                (
                    "gen_simple_open_fm",
                    "folder-open",
                    i18n::tr_zh_str("默认文件管理器协同"),
                    fm_summary,
                    open_fm,
                    fm_card_el,
                ),
                (
                    "gen_simple_open_i18n",
                    "globe",
                    i18n::tr_zh_str("自定义语言包管理器 (.t3klang.json)"),
                    i18n_summary,
                    open_i18n,
                    i18n_card_el,
                ),
                (
                    "gen_simple_open_engine",
                    "cpu",
                    i18n::tr_zh_str("运行模式与数据目录"),
                    engine_summary,
                    open_engine,
                    engine_card_el,
                ),
                (
                    "gen_simple_open_backup",
                    "cloud",
                    i18n::tr_zh_str("数据备份、云同步与本地迁移 (.t3kpack)"),
                    backup_summary,
                    open_backup,
                    backup_card_el,
                ),
                (
                    "gen_simple_open_privacy",
                    "shield",
                    i18n::tr_zh_str("隐私与数据透明 · 4 槽脱钩心跳预览"),
                    privacy_summary,
                    open_privacy,
                    privacy_card_el,
                ),
                (
                    "gen_simple_open_excl",
                    "shield-check",
                    i18n::tr_zh_str("全局免打扰排除应用名单"),
                    excl_summary,
                    open_excl,
                    excl_card_el,
                ),
            ];

            page = page
                .child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("zap", 14.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("快捷入口")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .child(
                                            std_button("gen-q-plugins", i18n::tr_zh_str("功能模块"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("boxes"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.navigate("plugins", None, cx);
                                                })),
                                        )
                                        .child(
                                            std_button("gen-q-hotkeys", i18n::tr_zh_str("快捷键一览"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("command"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.navigate("hotkeys", None, cx);
                                                })),
                                        )
                                        .child(
                                            std_button("gen-q-perf", i18n::tr_zh_str("性能与内存"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("memory-stick"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.navigate("performance", None, cx);
                                                })),
                                        )
                                        .child(
                                            std_button("gen-q-datadir", i18n::tr_zh_str("打开数据目录"), BTN_H_COMPACT)
                                                .ghost()
                                                .icon(t3k_btn_icon("folder-open"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "system.openFolder",
                                                        json!({ "path": data_dir_quick }),
                                                        i18n::tr_zh_str("已打开 Tools3000 配置与数据目录"),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        ),
                )
                .child(section_heading(i18n::tr_zh_str("进阶系统与同步工作台（按需点击展开）"), pal).text_start_dir());

            for (flag_key, icon_name, title, summary, is_open, card_opt) in rows {
                page = page.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .id(SharedString::from(format!("gen-srow-{flag_key}")))
                                .w_full()
                                .px(px(14.0))
                                .py(px(10.5))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(if is_open { pal.accent } else { pal.border_subtle })
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let cur = this.ui_flags.get(flag_key).copied().unwrap_or(false);
                                    this.ui_flags.insert(flag_key.to_string(), !cur);
                                    cx.notify();
                                }))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .items_center()
                                        .child(lucide_svg(icon_name, 14.5).text_color(pal.text_secondary))
                                        .child(truncated_text_with_tooltip(
                                            SharedString::from(format!("gen-stitle-{flag_key}")),
                                            title,
                                            13.0,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(status_pill(pal.text_muted, summary, pal))
                                        .child(
                                            lucide_svg(
                                                if is_open { "chevron-down" } else { icon_chevron_forward() },
                                                14.0,
                                            )
                                            .text_color(pal.text_muted),
                                        ),
                                ),
                        )
                        .when_some(card_opt, |c, el| c.child(el)),
                );
            }
        } else {
            // Standard / Advanced 模式：完整直显全部系统工作台
            page = page
                .when_some(fm_card_el, |c, el| c.child(el))
                .when_some(i18n_card_el, |c, el| c.child(el))
                .when_some(engine_card_el, |c, el| c.child(el))
                .when_some(backup_card_el, |c, el| c.child(el))
                .when_some(privacy_card_el, |c, el| c.child(el))
                .when_some(excl_card_el, |c, el| c.child(el));
        }

        // 底部独立紧凑「帮助与初始化引导」区域（从外观卡剥离的重开新手引导入口）
        page.child(
            elevated_card(pal)
                .p(px(14.0))
                .child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(9.0))
                                .items_center()
                                .child(lucide_svg("compass", 15.0).text_color(pal.text_secondary))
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
                                                .child(i18n::tr_zh_str("帮助与初始化引导")),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("随时重新浏览界面视图层级、主题材质与核心功能快速上手指引")),
                                        ),
                                ),
                        )
                        .child(
                            std_button("gen-reopen-onboarding", i18n::tr_zh_str("重开新手引导"), BTN_H_COMPACT)
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("compass"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_onboarding_modal(cx);
                                })),
                        ),
                ),
        )
    }

    fn render_engine_and_data_dir_card(
        &self,
        pal: GpuiPalette,
        is_portable: bool,
        data_dir: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("运行环境与数据目录")),
                                    )
                                    .child(status_pill(
                                        if is_portable { pal.accent } else { pal.success },
                                        if is_portable { i18n::tr_zh_str("便携模式") } else { i18n::tr_zh_str("标准安装模式") },
                                        pal,
                                    )),
                            )
                            .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_fmt_str("{{name}} · {{v2}} · 当前宿主内存 {{size}} MB", &[("name", &format!("{}", self.diag.gpu.primary_adapter_name)), ("v2", &format!("{}", if self.diag.warp_env_hint_applied {
                                    i18n::tr_zh_str("WARP 软渲染")
                                } else {
                                    i18n::tr_zh_str("D3D11 硬件加速")
                                })), ("size", &format!("{:.1}", current_working_set_mb()))]))),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("gen-goto-perf", i18n::tr_zh_str("性能与内存治理"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("memory-stick"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate("performance", None, cx);
                                    })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("hard-drive", 14.0).text_color(pal.text_muted))
                            .child(
                                truncated_text_with_tooltip(
                                    "gen-datadir-text",
                                    i18n::tr_zh_fmt_str("配置与数据目录：{{data_dir}}", &[("data_dir", &format!("{}", data_dir))]),
                                    12.2,
                                    FontWeight::MEDIUM,
                                    pal.text_secondary,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(
                        std_button("gen-open-datadir", i18n::tr_zh_str("打开数据目录"), BTN_H_COMPACT)
                            .ghost()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("folder-open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke_host_action(
                                    "system.openFolder",
                                    json!({ "path": data_dir }),
                                    i18n::tr_zh_str("已打开 Tools3000 配置与数据目录"),
                                    cx,
                                );
                            })),
                    ),
            )
    }

    fn render_file_manager_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fm_mode = self
            .file_manager_config
            .get("mode")
            .or_else(|| self.file_manager_config.pointer("/config/mode"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let fm_preset_id = self
            .file_manager_config
            .get("presetId")
            .or_else(|| self.file_manager_config.pointer("/config/presetId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_effective_name = self
            .file_manager_config
            .pointer("/effective/displayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_effective_source = self
            .file_manager_config
            .pointer("/effective/source")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_fallback_reason = self
            .file_manager_config
            .pointer("/effective/fallbackReason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let fm_custom_exe_backend = self
            .file_manager_config
            .get("customExePath")
            .or_else(|| self.file_manager_config.pointer("/config/customExePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_custom_folder_args_backend = self
            .file_manager_config
            .get("customOpenFolderArgs")
            .or_else(|| self.file_manager_config.pointer("/config/customOpenFolderArgs"))
            .and_then(Value::as_str)
            .unwrap_or("\"{path}\"")
            .to_string();
        let fm_custom_select_args_backend = self
            .file_manager_config
            .get("customSelectFileArgs")
            .or_else(|| self.file_manager_config.pointer("/config/customSelectFileArgs"))
            .and_then(Value::as_str)
            .unwrap_or("/select,\"{path}\"")
            .to_string();

        // 惰性初始化 3 个自定义命令草稿输入框，仅首次或后端值发生变化时同步
        let exe_inp = self.get_or_create_input(
            "fm-custom-exe",
            &i18n::tr_zh_str("例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE"),
            window,
            cx,
        );
        let folder_args_inp = self.get_or_create_input(
            "fm-custom-folder-args",
            &i18n::tr_zh_str("打开目录参数，例如 \"{path}\""),
            window,
            cx,
        );
        let select_args_inp = self.get_or_create_input(
            "fm-custom-select-args",
            &i18n::tr_zh_str("选中文件参数，例如 /select,\"{path}\""),
            window,
            cx,
        );
        let backend_sig = format!(
            "{fm_custom_exe_backend}|{fm_custom_folder_args_backend}|{fm_custom_select_args_backend}"
        );
        if self.ui_strings.get("fm_custom_synced_sig").map(String::as_str) != Some(backend_sig.as_str()) {
            self.ui_strings.insert("fm_custom_synced_sig".into(), backend_sig);
            let e_v = fm_custom_exe_backend.clone();
            let f_v = fm_custom_folder_args_backend.clone();
            let s_v = fm_custom_select_args_backend.clone();
            exe_inp.update(cx, |st, cx| st.set_value(e_v, window, cx));
            folder_args_inp.update(cx, |st, cx| st.set_value(f_v, window, cx));
            select_args_inp.update(cx, |st, cx| st.set_value(s_v, window, cx));
        }

        // 3 态浏览分段器（默认跟随后端 mode，仅切视图不立即写后端）
        let default_tab = if fm_mode.eq_ignore_ascii_case("custom") {
            "custom"
        } else if fm_mode.eq_ignore_ascii_case("preset") {
            "preset"
        } else {
            "auto"
        };
        let browse_tab = self
            .ui_strings
            .get("fm_browse_tab")
            .cloned()
            .unwrap_or_else(|| default_tab.to_string());

        let fm_detected: Vec<Value> = self
            .file_manager_config
            .get("detected")
            .or_else(|| self.file_manager_config.get("detectedManagers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // 构造动态管理器清单：联机时 100% 展示后端 detected 全量条目（含 11+ 款），离线时优雅兜底
        struct FmEntry {
            id: String,
            name: String,
            installed: bool,
            exe_path: String,
        }
        let entries: Vec<FmEntry> = if !fm_detected.is_empty() {
            fm_detected
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?.trim().to_string();
                    if id.is_empty() {
                        return None;
                    }
                    let name = item
                        .get("displayName")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    let installed = item
                        .get("installed")
                        .or_else(|| item.get("detected"))
                        .or_else(|| item.get("available"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let exe_path = item
                        .get("exePath")
                        .or_else(|| item.get("path"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some(FmEntry {
                        id,
                        name,
                        installed,
                        exe_path,
                    })
                })
                .collect()
        } else {
            FALLBACK_FILE_MANAGERS
                .iter()
                .map(|(id, name)| FmEntry {
                    id: (*id).to_string(),
                    name: i18n::tr_zh_str(name),
                    installed: *id == "explorer",
                    exe_path: String::new(),
                })
                .collect()
        };
        let installed_count = entries.iter().filter(|e| e.installed).count();

        let effective_summary = if !fm_effective_name.is_empty() {
            let src_zh = match fm_effective_source.as_str() {
                "custom" => i18n::tr_zh_str("自定义命令"),
                "preset" => i18n::tr_zh_str("指定预设"),
                "auto" | "system" | "default" => i18n::tr_zh_str("自动探测"),
                "fallback" => i18n::tr_zh_str("安全回退"),
                _ => String::new(),
            };
            if src_zh.is_empty() {
                i18n::tr_zh_fmt_str("当前生效：{{fm_effective_name}}", &[("fm_effective_name", &format!("{}", fm_effective_name))])
            } else {
                i18n::tr_zh_fmt_str("当前生效：{{fm_effective_name}}（{{src_zh}}）", &[("fm_effective_name", &format!("{}", fm_effective_name)), ("src_zh", &format!("{}", src_zh))])
            }
        } else if fm_mode.eq_ignore_ascii_case("custom") && !fm_custom_exe_backend.is_empty() {
            i18n::tr_zh_fmt_str("当前自定义程序：{{fm_custom_exe_backend}}", &[("fm_custom_exe_backend", &format!("{}", fm_custom_exe_backend))])
        } else {
            i18n::tr_zh_str("当前模式：自动跟随系统默认文件管理器")
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("默认文件管理器协同")),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        i18n::tr_zh_fmt_str("已探测 {{installed_count}}/{{count}} 款", &[("installed_count", &format!("{}", installed_count)), ("count", &format!("{}", entries.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("用于搜索定位文件、截图历史打开目录与全局路径跳转")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("fm-refresh-detect", i18n::tr_zh_str("重新探测"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_file_manager",
                                            "general.getFileManagerConfig",
                                            json!({ "forceRefresh": true }),
                                            cx,
                                        );
                                        this.toast_text = Some((i18n::tr_zh_str("正在重新扫描本机已安装的文件管理器..."), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("fm-test-open", i18n::tr_zh_str("测试打开"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "general.testFileManager",
                                            json!({}),
                                            i18n::tr_zh_str("已使用当前生效的文件管理器打开测试目录"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 生效状态条 + 回退警告条
            .child(
                h_dir()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("folder-open", 14.0).text_color(pal.accent_text))
                            .child(
                                truncated_text_with_tooltip(
                                    "fm-effective-summary",
                                    effective_summary,
                                    12.4,
                                    FontWeight::MEDIUM,
                                    pal.text_primary,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(status_pill(
                        pal.text_muted,
                        match fm_mode.as_str() {
                            "custom" => i18n::tr_zh_str("模式：自定义命令"),
                            "preset" => i18n::tr_zh_str("模式：指定管理器"),
                            _ => i18n::tr_zh_str("模式：跟随系统"),
                        },
                        pal,
                    )),
            )
            .when(!fm_fallback_reason.is_empty(), |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x22 } else { 0x18 }))
                        .border_1()
                        .border_color(hex_alpha(0xF59E0B, 0x70))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 14.5).text_color(pal.warning))
                        .child(
                            div()
                                .flex_1()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh_fmt_str("已触发安全回退：{{fm_fallback_reason}}", &[("fm_fallback_reason", &format!("{}", fm_fallback_reason))])),
                        ),
                )
            })
            // 3 态浏览分段器
            .child(
                segmented_track(pal)
                    .w_full()
                    .child(
                        segmented_item("fm-tab-auto", i18n::tr_zh_str("跟随系统自动探测"), browse_tab == "auto", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "auto".into());
                                this.invoke_host_action_and_refresh(
                                    "general.updateFileManagerConfig",
                                    json!({ "mode": "auto" }),
                                    i18n::tr_zh_str("已切换为跟随系统自动探测文件管理器"),
                                    "general",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        segmented_item(
                            "fm-tab-preset",
                            i18n::tr_zh_fmt_str("已安装管理器 ({{count}})", &[("count", &format!("{}", entries.len()))]),
                            browse_tab == "preset",
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings.insert("fm_browse_tab".into(), "preset".into());
                            cx.notify();
                        })),
                    )
                    .child(
                        segmented_item("fm-tab-custom", i18n::tr_zh_str("自定义启动命令"), browse_tab == "custom", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                                cx.notify();
                            })),
                    ),
            )
            // 模式面板主体
            .child(match browse_tab.as_str() {
                "auto" => h_dir()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .gap(px(8.0))
                    .items_center()
                    .child(lucide_svg("sparkles", 14.0).text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str("自动识别系统默认第三方文件管理器（如 Directory Opus、Files、OneCommander 等），未设置时回落至 Windows 资源管理器。")),
                    )
                    .into_any_element(),
                "custom" => v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("自定义可执行程序路径")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&exe_inp).cleanable(true)))
                                    .child(
                                        std_button("fm-browse-custom-exe", i18n::tr_zh_str("浏览 EXE..."), BTN_H_STANDARD)
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text =
                                                        Some((i18n::tr_zh_str("独立预览模式无法打开本地文件选择器"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                this.fetch_rpc_into(
                                                    "__fm_browse_draft",
                                                    "general.browseFileManagerExe",
                                                    json!({}),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("打开目录启动参数")),
                                    )
                                    .child(Input::new(&folder_args_inp).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("定位选中文件启动参数")),
                                    )
                                    .child(Input::new(&select_args_inp).cleanable(true)),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("支持参数占位符：")),
                                    )
                                    .child(kbd_cap("{path}", pal))
                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("完整路径")))
                                    .child(kbd_cap("{dir}", pal))
                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("父目录")))
                                    .child(kbd_cap("{name}", pal))
                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("文件名"))),
                            )
                            .child(
                                std_button("fm-save-custom", i18n::tr_zh_str("保存并启用自定义程序"), BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let exe = exe_inp.read(cx).value().trim().to_string();
                                        if exe.is_empty() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("请先填写或浏览选择自定义文件管理器可执行文件 (.exe)"), true));
                                            cx.notify();
                                            return;
                                        }
                                        let open_args = folder_args_inp.read(cx).value().trim().to_string();
                                        let sel_args = select_args_inp.read(cx).value().trim().to_string();
                                        this.invoke_host_action_and_refresh(
                                            "general.updateFileManagerConfig",
                                            json!({
                                                "mode": "custom",
                                                "customExePath": exe,
                                                "customOpenFolderArgs": open_args,
                                                "customSelectFileArgs": sel_args,
                                            }),
                                            i18n::tr_zh_str("已保存并启用自定义文件管理器"),
                                            "general",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element(),
                _ => h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(entries.into_iter().map(|entry| {
                        let active = fm_mode.eq_ignore_ascii_case("preset")
                            && fm_preset_id.eq_ignore_ascii_case(&entry.id);
                        let pid = entry.id.clone();
                        let display_name = entry.name.clone();
                        let label = if entry.installed {
                            i18n::tr_zh_fmt_str("{{name}} · 已安装", &[("name", &format!("{}", entry.name))])
                        } else {
                            entry.name.clone()
                        };
                        let tip_path = if entry.exe_path.is_empty() {
                            if entry.installed {
                                i18n::tr_zh_fmt_str("{{name}}（系统已探测可用）", &[("name", &format!("{}", entry.name))])
                            } else {
                                i18n::tr_zh_fmt_str("{{name}}（当前未探测到安装路径，选中后将按需探测或回退资源管理器）", &[("name", &format!("{}", entry.name))])
                            }
                        } else {
                            i18n::tr_zh_fmt_str("{{name}} · 路径：{{path}}", &[("name", &format!("{}", entry.name)), ("path", &format!("{}", entry.exe_path))])
                        };
                        selectable_chip(
                            SharedString::from(format!("fm-preset-{}", entry.id)),
                            label,
                            active,
                            pal,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip_path.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.invoke_host_action_and_refresh(
                                "general.updateFileManagerConfig",
                                json!({ "mode": "preset", "presetId": pid }),
                                i18n::tr_zh_fmt_str("已切换默认文件管理器为：{{display_name}}", &[("display_name", &format!("{}", display_name))]),
                                "general",
                                cx,
                            );
                        }))
                    }))
                    .into_any_element(),
            })
    }

    /// 统一处理拖入「常规设置」自定义语言包的文件路径（原生 OLE on_drop 与管理员 UIPI 穿透桥共享 SSOT）
    pub(in crate::views::settings_view) fn handle_general_langpack_dropped_paths(
        &mut self,
        dropped: &[std::path::PathBuf],
        cx: &mut Context<Self>,
    ) {
        if dropped.is_empty() {
            return;
        }
        let json_path = dropped.iter().find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
        });
        let Some(target) = json_path else {
            self.toast_text = Some((
                i18n::tr_zh_str("请拖入 .json 或 .t3klang.json 格式的自定义语言包文件"),
                true,
            ));
            cx.notify();
            return;
        };
        if !is_ipc_connected() {
            self.toast_text = Some((i18n::tr_zh_str("独立预览模式无法导入本地语言包"), true));
            cx.notify();
            return;
        }
        let path_str = target.to_string_lossy().to_string();
        let fname = target
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| i18n::tr_zh_str("语言包文件"));
        self.toast_text = Some((
            i18n::tr_zh_fmt_str(
                "正在校验并导入语言包：{{fname}}...",
                &[("fname", &format!("{}", fname))],
            ),
            false,
        ));
        self.fetch_rpc_into(
            "__i18n_action_res",
            "i18n.importLanguagePack",
            json!({ "filePath": path_str, "activate": true }),
            cx,
        );
        cx.notify();
    }

    fn render_custom_lang_packs_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let expanded = self.ui_flags.get("i18n_packs_open").copied().unwrap_or(false);
        let export_mode_raw = self
            .ui_strings
            .get("i18n_export_mode")
            .map(String::as_str)
            .unwrap_or("current");
        let export_mode = match export_mode_raw {
            "template" | "new-language" => "template".to_string(),
            _ => "current".to_string(),
        };
        let export_base_raw = self
            .ui_strings
            .get("i18n_export_base")
            .map(String::as_str)
            .unwrap_or("zh-CN");
        let export_base = if export_base_raw.eq_ignore_ascii_case("en-US") {
            "en".to_string()
        } else {
            export_base_raw.to_string()
        };
        let active_lang = self
            .domains
            .get("general")
            .and_then(|v| v.get("language"))
            .and_then(Value::as_str)
            .unwrap_or(&self.lang)
            .to_string();

        elevated_card(pal)
            .id("gen-i18n-packs-card")
            .p(px(16.0))
            .gap(px(12.0))
            // 原生支持直接拖放 .json / .t3klang.json 自定义语言包文件安装并热切换
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                this.handle_general_langpack_dropped_paths(paths.paths(), cx);
            }))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("globe", 15.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("自定义语言包管理器 (.t3klang.json)")),
                                    )
                                    .child(status_pill(
                                        if self.custom_lang_packs.is_empty() {
                                            pal.text_muted
                                        } else {
                                            pal.accent
                                        },
                                        i18n::tr_zh_fmt_str("已安装 {{count}} 个", &[("count", &format!("{}", self.custom_lang_packs.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("支持精校官方译文或贡献全新社区语种，可直接将 .json 语言包文件拖入本卡片即时安装生效")),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("i18n-import-btn", i18n::tr_zh_str("导入语言包"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("upload"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法导入本地语言包"), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.fetch_rpc_into(
                                            "__i18n_action_res",
                                            "i18n.importLanguagePack",
                                            json!({ "activate": true }),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("i18n-reload-top-btn", i18n::tr_zh_str("重载语言包"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法重载本地语言包"), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.fetch_rpc_into(
                                            "__i18n_action_res",
                                            "i18n.reloadCustomPacks",
                                            json!({}),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button(
                                    "i18n-toggle-panel",
                                    if expanded { i18n::tr_zh_str("收起管理面板") } else { i18n::tr_zh_str("管理与导出") },
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon(if expanded {
                                    "chevron-down"
                                } else {
                                    icon_chevron_forward()
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur = this.ui_flags.get("i18n_packs_open").copied().unwrap_or(false);
                                    this.ui_flags.insert("i18n_packs_open".into(), !cur);
                                    if !cur {
                                        this.fetch_rpc_into(
                                            "_custom_lang_packs",
                                            "i18n.listCustomPacks",
                                            json!({}),
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .when(expanded, |card| {
                card.child(flat_divider(pal))
                    // 拖放安装提示区
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("upload", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("将 .t3klang.json 或 .json 语言包文件直接拖放到本卡片任意区域，即可自动校验安装并激活。")),
                            ),
                    )
                    // 导出模式 + 操作按钮区
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("导出模式：")),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    "i18n-exp-current",
                                                    i18n::tr_zh_str("精校官方词条"),
                                                    export_mode == "current",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_mode".into(), "current".into());
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "i18n-exp-template",
                                                    i18n::tr_zh_str("新建语言模板"),
                                                    export_mode == "template",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_mode".into(), "template".into());
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child({
                                        let export_base_click = export_base.clone();
                                        let export_mode_click = export_mode.clone();
                                        std_button("i18n-export-btn", i18n::tr_zh_str("导出语言包"), BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mode = export_mode_click.clone();
                                                let base = export_base_click.clone();
                                                let ui_entries = crate::i18n::export_entries_for_base(&base);
                                                this.fetch_rpc_into(
                                                    "__i18n_action_res",
                                                    "i18n.exportLanguagePack",
                                                    json!({
                                                        "baseLang": base,
                                                        "mode": mode,
                                                        "uiEntries": ui_entries
                                                    }),
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(
                                        std_button("i18n-open-dir", i18n::tr_zh_str("打开目录"), BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "i18n.openCustomPacksFolder",
                                                    json!({}),
                                                    i18n::tr_zh_str("已打开自定义语言包目录"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 基准语种全量 16 种官方语种选择矩阵
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("导出基准语种（16 种官方语种）")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .children(OFFICIAL_EXPORT_BASE_LANGS.iter().map(|(code, native)| {
                                        let active = export_base.eq_ignore_ascii_case(code);
                                        let next_code = (*code).to_string();
                                        selectable_chip(
                                            SharedString::from(format!("i18n-base-{code}")),
                                            format!("{native} ({code})"),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_strings
                                                .insert("i18n_export_base".into(), next_code.clone());
                                            cx.notify();
                                        }))
                                    })),
                            ),
                    )
                    // 已安装语言包列表
                    .child(if self.custom_lang_packs.is_empty() {
                        div()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("尚未安装自定义语言包。点击上方「导出语言包」即可生成 .t3klang.json 文件开始定制，或直接拖入社区分享包。"))
                            .into_any_element()
                    } else {
                        v_flex()
                            .rounded(px(R_CONTROL))
                            .border_1()
                            .border_color(pal.border_hairline)
                            .overflow_hidden()
                            .children(self.custom_lang_packs.iter().enumerate().map(|(i, pack)| {
                                let pid = pack
                                    .get("id")
                                    .or_else(|| pack.get("code"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let is_official_override = pack
                                    .get("isOfficialOverride")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let official_tag = pack
                                    .get("officialTag")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                // 激活自定义语言包写入 language 时必须带 custom: 前缀（官方覆写包使用对应官方标签）
                                let lang_pref = if is_official_override && !official_tag.is_empty() {
                                    official_tag
                                } else if pid.starts_with("custom:") {
                                    pid.clone()
                                } else {
                                    format!("custom:{pid}")
                                };
                                let name = pack
                                    .get("nativeName")
                                    .or_else(|| pack.get("name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(&pid)
                                    .to_string();
                                let author = pack.get("author").and_then(Value::as_str).unwrap_or("");
                                let ver = pack.get("version").and_then(Value::as_str).unwrap_or("");
                                let entry_count = pack
                                    .get("entryCount")
                                    .or_else(|| pack.get("uiEntryCount"))
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                let is_active = !pid.is_empty()
                                    && (active_lang.eq_ignore_ascii_case(&lang_pref)
                                        || (is_official_override && active_lang.eq_ignore_ascii_case(&pid)));
                                let lang_pref_act = lang_pref.clone();
                                let name_act = name.clone();
                                let pid_del = pid.clone();
                                let name_del = name.clone();

                                let mut meta_parts = vec![pid.clone()];
                                if !author.is_empty() {
                                    meta_parts.push(i18n::tr_zh_fmt_str("作者 {{author}}", &[("author", &format!("{}", author))]));
                                }
                                if !ver.is_empty() {
                                    meta_parts.push(format!("v{ver}"));
                                }
                                if entry_count > 0 {
                                    meta_parts.push(i18n::tr_zh_fmt_str("{{entry_count}} 条译文", &[("entry_count", &format!("{}", entry_count))]));
                                }

                                h_dir()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .min_w_0()
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!("i18n-pack-name-{i}")),
                                                        name,
                                                        12.8,
                                                        FontWeight::SEMIBOLD,
                                                        pal.text_primary,
                                                    ))
                                                    .when(is_active, |r| {
                                                        r.child(status_pill(pal.success, i18n::tr_zh_str("当前使用中"), pal))
                                                    }),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("i18n-pack-meta-{i}")),
                                                    meta_parts.join(" · "),
                                                    11.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .when(!is_active, |r| {
                                                r.child(
                                                    std_button(
                                                        SharedString::from(format!("i18n-use-{i}")),
                                                        i18n::tr_zh_str("启用此语言包"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.lang = lang_pref_act.clone();
                                                        this.invoke_host_action_and_refresh(
                                                            "general.updateSettings",
                                                            json!({ "language": lang_pref_act }),
                                                            i18n::tr_zh_fmt_str("已切换界面语言为：{{name_act}}", &[("name_act", &format!("{}", name_act))]),
                                                            "general",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                            .child(
                                                sys_flat_trash_button(
                                                    SharedString::from(format!("i18n-rm-{i}")),
                                                    i18n::tr_zh_str("卸载自定义语言包"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_confirm_modal(
                                                        i18n::tr_zh_str("卸载自定义语言包"),
                                                        i18n::tr_zh_fmt_str("确定要卸载自定义语言包「{{name_del}} ({{pid_del}})」吗？", &[("name_del", &format!("{}", name_del)), ("pid_del", &format!("{}", pid_del))]),
                                                        i18n::tr_zh_str("确认卸载"),
                                                        true,
                                                        "i18n.removeCustomPack",
                                                        json!({ "id": pid_del }),
                                                        i18n::tr_zh_fmt_str("已卸载语言包：{{name_del}}", &[("name_del", &format!("{}", name_del))]),
                                                        "general",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    })
            })
    }

    /// 可视化重构「隐私与数据透明 — 3 槽脱钩心跳预览卡」（彻底消灭原始 JSON！）
    fn render_privacy_transparency_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = &self.privacy_ping_preview;
        let has_live_preview = p.as_object().map(|o| !o.is_empty()).unwrap_or(false);

        let check_updates_enabled = p
            .get("checkUpdatesEnabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("checkUpdates"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        let anonymous_ping_enabled = p
            .get("anonymousPingEnabled")
            .or_else(|| p.get("telemetryEnabled"))
            .or_else(|| p.get("enabled"))
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("anonymousUpdatePing").or_else(|| g.get("anonymousTelemetry")))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);

        // 优先兼容后端 slots 为 JSON Object `{ "latest": ..., "env": ..., "mod": ... }`，并兜底 Array 与顶层字段
        let slot_val = |idx: usize, keys: &[&str]| -> Option<&Value> {
            if let Some(slots_obj) = p.get("slots").and_then(Value::as_object) {
                for k in keys {
                    if let Some(v) = slots_obj.get(*k) {
                        return Some(v);
                    }
                }
            }
            if let Some(slots_arr) = p.get("slots").and_then(Value::as_array) {
                if let Some(v) = slots_arr.get(idx) {
                    return Some(v);
                }
            }
            for k in keys {
                if let Some(v) = p.get(*k) {
                    return Some(v);
                }
            }
            None
        };

        let s1 = slot_val(0, &["latest", "updateCheck", "slot1"]);
        let s2 = slot_val(1, &["env", "envPing", "environment", "slot2"]);
        let s3 = slot_val(2, &["mod", "modulePing", "modules", "slot3"]);
        let s4 = slot_val(3, &["pref", "prefPing", "preferences", "slot4"]);

        let s1_active = s1
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled);
        let s1_param_free = s1
            .and_then(|o| o.get("parameterFree").and_then(Value::as_bool))
            .unwrap_or(!anonymous_ping_enabled);
        let s2_active = s2
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled && anonymous_ping_enabled);
        let s3_active = s3
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled && anonymous_ping_enabled);
        let s4_active = s4
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled && anonymous_ping_enabled);

        let format_slot_url = |v: Option<&Value>, active: bool, inactive_msg: &str| -> String {
            if !active {
                return inactive_msg.to_string();
            }
            if let Some(raw) = v
                .and_then(|o| o.get("url").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if raw.starts_with("GET ") || raw.starts_with("POST ") {
                    return raw.to_string();
                }
                return format!("GET {raw}");
            }
            if has_live_preview {
                return inactive_msg.to_string();
            }
            i18n::tr_zh_str("等待联机读取本机真实预览载荷")
        };

        let s1_url = format_slot_url(s1, s1_active, &i18n::tr_zh_str("自动检查更新已关闭（零外联请求）"));
        let s2_url = format_slot_url(s2, s2_active, &i18n::tr_zh_str("已静默关闭（零外联请求）"));
        let s3_url = format_slot_url(s3, s3_active, &i18n::tr_zh_str("已静默关闭（零外联请求）"));
        let s4_url = format_slot_url(s4, s4_active, &i18n::tr_zh_str("已静默关闭（零外联请求）"));

        let mut s1_chips: Vec<String> = Vec::new();
        if !s1_active {
            s1_chips.push(i18n::tr_zh_str("已停用 · 0 请求"));
        } else if s1_param_free {
            s1_chips.push(i18n::tr_zh_str("无参数纯拉取"));
            s1_chips.push(i18n::tr_zh_str("零个人字段"));
        } else {
            s1_chips.push(i18n::tr_zh_str("只读版本核对"));
            if s1.and_then(|o| o.get("sentDay").and_then(Value::as_bool)).unwrap_or(false) {
                s1_chips.push(i18n::tr_zh_str("今日已计"));
            }
            if s1.and_then(|o| o.get("sentMonth").and_then(Value::as_bool)).unwrap_or(false) {
                s1_chips.push(i18n::tr_zh_str("本月已计"));
            }
        }

        let s2_sent_month = s2
            .and_then(|o| o.get("sentThisMonth").and_then(Value::as_bool))
            .unwrap_or(false);
        let s2_fields: Vec<String> = if !s2_active {
            vec![i18n::tr_zh_str("已停用 · 0 请求")]
        } else {
            s2.and_then(|o| o.get("fields").or_else(|| o.get("params")).and_then(Value::as_object))
                .map(|obj| {
                    obj.iter()
                        .take(8)
                        .map(|(k, v)| {
                            let vs = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                            format!("{k}={vs}")
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        let s3_counted = s3
            .and_then(|o| {
                o.get("sentThisMonth")
                    .or_else(|| o.get("alreadyCountedThisMonth"))
                    .or_else(|| o.get("countedThisMonth"))
                    .or_else(|| o.get("counted"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        let s3_waiting = s3
            .and_then(|o| o.get("waitingSteadyState").and_then(Value::as_bool))
            .or_else(|| p.get("steadyStateReady").and_then(Value::as_bool).map(|r| !r))
            .unwrap_or(false);
        let s3_ready_hours = s3
            .and_then(|o| o.get("remainingHours").or_else(|| o.get("hoursRemaining")).and_then(Value::as_f64))
            .or_else(|| p.get("steadyStateRemainingHours").and_then(Value::as_f64));
        let s3_status_text = if !check_updates_enabled {
            i18n::tr_zh_str("自动更新检查已关闭，本月零外联请求")
        } else if !anonymous_ping_enabled || !s3_active {
            i18n::tr_zh_str("匿名心跳已关闭，本月不会发送模块分布统计")
        } else if s3_counted {
            i18n::tr_zh_str("本月已完成一次匿名汇总，本周期不再重复上报")
        } else if s3_waiting {
            if let Some(rem) = s3_ready_hours.filter(|r| *r > 0.05) {
                i18n::tr_zh_fmt_str("72 小时稳态门限蓄积中（还需约 {{rem}} 小时）", &[("rem", &format!("{:.0}", rem))])
            } else {
                i18n::tr_zh_str("72 小时稳态门限蓄积中，达标后每月仅汇总一次")
            }
        } else {
            i18n::tr_zh_str("已达 72 小时稳态门限，仅按月匿名汇总一次启用模块")
        };

        let mut s3_mods: Vec<String> = Vec::new();
        if !s3_active {
            s3_mods.push(i18n::tr_zh_str("已停用 · 0 请求"));
        } else if let Some(s3_obj) = s3 {
            if let Some(arr) = s3_obj
                .get("enabledModules")
                .or_else(|| s3_obj.get("modules"))
                .and_then(Value::as_array)
            {
                for item in arr.iter().filter_map(Value::as_str).take(8) {
                    s3_mods.push(ltr_isolate(item).to_string());
                }
            } else if let Some(fields_obj) = s3_obj.get("fields").and_then(Value::as_object) {
                if let Some(f_arr) = fields_obj.get("f").and_then(Value::as_array) {
                    let toks: Vec<&str> = f_arr.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).collect();
                    for tok in toks.iter().take(8) {
                        s3_mods.push(ltr_isolate(tok).to_string());
                    }
                    if toks.len() > 8 {
                        s3_mods.push(ltr_isolate(&format!("+{}", toks.len() - 8)).to_string());
                    }
                } else if let Some(f_str) = fields_obj.get("f").and_then(Value::as_str) {
                    for tok in f_str.split(',').map(str::trim).filter(|s| !s.is_empty()).take(8) {
                        s3_mods.push(ltr_isolate(tok).to_string());
                    }
                }
                if let Some(ocr) = fields_obj.get("ocr").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    s3_mods.push(ltr_isolate(&format!("ocr={ocr}")).to_string());
                }
                if let Some(idx) = fields_obj.get("idx").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    s3_mods.push(ltr_isolate(&format!("idx={idx}")).to_string());
                }
            }
        }

        let s4_counted = s4
            .and_then(|o| {
                o.get("sentThisMonth")
                    .or_else(|| o.get("alreadyCountedThisMonth"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        let s4_waiting = s4
            .and_then(|o| o.get("waitingSteadyState").and_then(Value::as_bool))
            .unwrap_or(s3_waiting);
        let s4_status_text = if !check_updates_enabled {
            i18n::tr_zh_str("自动更新检查已关闭，本月零外联请求")
        } else if !anonymous_ping_enabled || !s4_active {
            i18n::tr_zh_str("匿名心跳已关闭，本槽保持零外联请求")
        } else if s4_counted {
            i18n::tr_zh_str("本月已完成一次低熵默认偏好与粗粒度区域汇总，本周期不再重复上报")
        } else if s4_waiting {
            if let Some(rem) = s3_ready_hours.filter(|r| *r > 0.05) {
                i18n::tr_zh_fmt_str("72 小时稳态门限蓄积中（还需约 {{rem}} 小时）", &[("rem", &format!("{:.0}", rem))])
            } else {
                i18n::tr_zh_str("72 小时稳态门限蓄积中，达标后每月仅汇总一次")
            }
        } else {
            i18n::tr_zh_str("独立低熵偏好与粗粒度系统区域桶（Top 20 + other），剥离版本/硬件/语言，每月仅汇总一次")
        };
        let format_pref_chip = |k: &str, vs: &str| -> String {
            let label = match (k, vs) {
                ("sh", "files") => Some(i18n::tr_zh_str("全盘文件")),
                ("sh", "launcher") => Some(i18n::tr_zh_str("启动器")),
                ("sh", "recent") => Some(i18n::tr_zh_str("最近历史")),
                ("cp", "toolbar") => Some(i18n::tr_zh_str("停在工具栏")),
                ("cp", "pin") => Some(i18n::tr_zh_str("立即贴图")),
                ("cp", "copy") => Some(i18n::tr_zh_str("立即复制")),
                ("cp", "ocr") => Some(i18n::tr_zh_str("立即识字")),
                ("cp", "translate") => Some(i18n::tr_zh_str("立即翻译")),
                ("cg", "std") => Some(i18n::tr_zh_str("标准区块")),
                ("cg", "fine") => Some(i18n::tr_zh_str("精细控件")),
                ("cg", "off") => Some(i18n::tr_zh_str("关闭探测")),
                ("sw", "1") => Some(i18n::tr_zh_str("接管 Win+S")),
                ("sw", "0") => Some(i18n::tr_zh_str("不接管 Win+S")),
                ("tm", "free") => Some(i18n::tr_zh_str("免费翻译")),
                ("tm", "byok") => Some(i18n::tr_zh_str("自带密钥")),
                ("tm", "local") => Some(i18n::tr_zh_str("本地翻译")),
                ("sm", "full") => Some(i18n::tr_zh_str("内存常驻")),
                ("sm", "trim") => Some(i18n::tr_zh_str("闲置收缩")),
                ("sm", "stop") => Some(i18n::tr_zh_str("闲置停服")),
                ("mat", "mica") => Some(i18n::tr_zh_str("云母材质")),
                ("mat", "acrylic") => Some(i18n::tr_zh_str("亚克力材质")),
                ("mat", "solid") => Some(i18n::tr_zh_str("实底纸面")),
                ("rg", "other") => Some(i18n::tr_zh_str("其余区域")),
                _ => None,
            };
            let kv = ltr_isolate(&format!("{k}={vs}"));
            label.map(|txt| format!("{kv} · {txt}")).unwrap_or_else(|| kv.to_string())
        };
        let s4_fields: Vec<String> = if !s4_active {
            vec![i18n::tr_zh_str("已停用 · 0 请求")]
        } else {
            s4.and_then(|o| o.get("fields").or_else(|| o.get("params")).and_then(Value::as_object))
                .map(|obj| {
                    const ORDER: [&str; 8] = ["sh", "cp", "cg", "sw", "tm", "sm", "mat", "rg"];
                    let mut keys: Vec<&str> = ORDER.into_iter().filter(|k| obj.contains_key(*k)).collect();
                    keys.extend(obj.keys().map(String::as_str).filter(|k| !ORDER.contains(k)));
                    keys.into_iter()
                        .map(|k| {
                            let v = &obj[k];
                            let vs = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                            format_pref_chip(k, &vs)
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        let render_slot_card = |slot_id: &'static str,
                                badge: String,
                                title: String,
                                desc: String,
                                url: String,
                                chips: Vec<String>,
                                accent_col: Hsla,
                                active: bool| {
            v_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .p(px(12.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .when(!active, |el| el.opacity(0.75))
                .gap(px(7.0))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            truncated_text_with_tooltip(
                                SharedString::from(format!("priv-slot-title-{slot_id}")),
                                title,
                                12.8,
                                FontWeight::SEMIBOLD,
                                pal.text_primary,
                            )
                            .flex_1(),
                        )
                        .child(status_pill(accent_col, badge, pal)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .text_color(pal.text_muted)
                        .child(desc),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(R_CHIP))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .child(
                            truncated_text_with_tooltip(
                                SharedString::from(format!("priv-slot-url-{slot_id}")),
                                if url.starts_with("GET ") || url.starts_with("POST ") {
                                    ltr_isolate(&url).to_string()
                                } else {
                                    url
                                },
                                11.8,
                                FontWeight::MEDIUM,
                                if active { pal.text_secondary } else { pal.text_muted },
                            )
                            .w_full()
                            .font_family(cached_mono_font_family()),
                        ),
                )
                .when(!chips.is_empty(), |c| {
                    c.child(h_dir().gap(px(4.0)).flex_wrap().children(chips.into_iter().map(|ch| {
                        div()
                            .px(px(6.5))
                            .py(px(1.5))
                            .rounded(px(R_CHIP))
                            .bg(pal.control_track)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(ch)
                    })))
                })
        };

        let redlines = [
            i18n::tr_zh_str("零设备 ID / 硬件序列号"),
            i18n::tr_zh_str("零剪贴板与屏幕截图内容"),
            i18n::tr_zh_str("零搜索关键词与本地文件名"),
            i18n::tr_zh_str("零第三方追踪 SDK 与 Cookie"),
            i18n::tr_zh_str("4 槽物理脱钩不可交叉关联"),
            i18n::tr_zh_str("100% 开源可审计且可随时关闭"),
        ];

        let (header_badge_col, header_badge_lbl) = if !check_updates_enabled {
            (pal.success, i18n::tr_zh_str("离线零请求保护"))
        } else if !anonymous_ping_enabled {
            (pal.success, i18n::tr_zh_str("匿名心跳已关闭"))
        } else {
            (pal.success, i18n::tr_zh_str("4 槽透明运行中"))
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("shield", 15.0).text_color(pal.success))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("隐私与数据透明 · 4 槽脱钩心跳预览")),
                                    )
                                    .child(status_pill(header_badge_col, header_badge_lbl, pal)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("全部对外网络载荷完全透明公开，4 条无状态短请求彼此隔离，无法追踪任何个人身份")),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("priv-refresh", i18n::tr_zh_str("刷新预览"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_privacy_ping",
                                            "general.getPrivacyPingPreview",
                                            json!({}),
                                            cx,
                                        );
                                        this.toast_text = Some((i18n::tr_zh_str("已刷新 4 槽脱钩心跳透明预览"), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("priv-open-stats", i18n::tr_zh_str("查看公开实时统计"), BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": "https://tools3000.org/stats.html" }),
                                            i18n::tr_zh_str("已在浏览器打开公开实时统计看板"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 离线零请求 / 匿名心跳关闭保护状态横幅
            .when(!check_updates_enabled, |col| {
                col.child(notice_banner(
                    "shield-check",
                    pal.success,
                    i18n::tr_zh_str("离线零请求保护已生效"),
                    i18n::tr_zh_str("自动检查更新已关闭，Tools3000 后台 100% 零对外网络请求，下方全部 4 槽均处于静默停用状态。"),
                    pal,
                ))
            })
            .when(check_updates_enabled && !anonymous_ping_enabled, |col| {
                col.child(notice_banner(
                    "shield-check",
                    pal.success,
                    i18n::tr_zh_str("离线零统计保护已生效（匿名心跳已关闭）"),
                    i18n::tr_zh_str("Slot 2（环境脉搏）、Slot 3（模块洞察）与 Slot 4（默认偏好）已彻底关闭并保持零请求；仅 Slot 1 在检查更新时发起无参数纯版本拉取。"),
                    pal,
                ))
            })
            // 2×2 四槽脱钩透明卡片（4 槽 URL 全部接入 truncated_text_with_tooltip 防截断）
            .child(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(render_slot_card(
                                "latest",
                                if !s1_active {
                                    i18n::tr_zh_str("已关闭")
                                } else if s1_param_free {
                                    i18n::tr_zh_str("无参数")
                                } else {
                                    "Slot 1".to_string()
                                },
                                i18n::tr_zh_str("版本更新检查 (/v1/latest)"),
                                if !s1_active {
                                    i18n::tr_zh_str("自动检查更新已关闭，本槽不会发起任何网络请求。")
                                } else if s1_param_free {
                                    i18n::tr_zh_str("仅拉取公开发行版本号与校验信息，不携带任何统计查询参数或用户标识。")
                                } else {
                                    i18n::tr_zh_str("检查更新时拉取发行版本信息，配合本地日/周/月标记防重复计数，零设备 ID。")
                                },
                                s1_url,
                                s1_chips,
                                if s1_active { pal.accent } else { pal.text_muted },
                                s1_active,
                            ))
                            .child(render_slot_card(
                                "env",
                                if !s2_active {
                                    i18n::tr_zh_str("已关闭")
                                } else if s2_sent_month {
                                    i18n::tr_zh_str("本月已计")
                                } else {
                                    "Slot 2".to_string()
                                },
                                i18n::tr_zh_str("运行环境脉搏 (/v1/env)"),
                                if !s2_active {
                                    i18n::tr_zh_str("匿名心跳或更新检查已关闭，本槽保持零外联请求。")
                                } else {
                                    i18n::tr_zh_str("仅按月上报粗粒度系统版本、屏幕与内存分桶，用于决策 x64/ARM64 与低内存优化重心。")
                                },
                                s2_url,
                                s2_fields,
                                if s2_active { pal.success } else { pal.text_muted },
                                s2_active,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(render_slot_card(
                                "mod",
                                if !s3_active {
                                    i18n::tr_zh_str("已关闭")
                                } else if s3_counted {
                                    i18n::tr_zh_str("本月已计")
                                } else {
                                    "Slot 3".to_string()
                                },
                                i18n::tr_zh_str("模块洞察 (/v1/mod)"),
                                s3_status_text,
                                s3_url,
                                s3_mods,
                                if !s3_active {
                                    pal.text_muted
                                } else if s3_counted {
                                    pal.success
                                } else {
                                    pal.warning
                                },
                                s3_active,
                            ))
                            .child(render_slot_card(
                                "pref",
                                if !s4_active {
                                    i18n::tr_zh_str("已关闭")
                                } else if s4_counted {
                                    i18n::tr_zh_str("本月已计")
                                } else {
                                    "Slot 4".to_string()
                                },
                                i18n::tr_zh_str("默认偏好与区域 (/v1/pref)"),
                                s4_status_text,
                                s4_url,
                                s4_fields,
                                if !s4_active {
                                    pal.text_muted
                                } else if s4_counted {
                                    pal.success
                                } else {
                                    pal.accent
                                },
                                s4_active,
                            )),
                    ),
            )
            // 6 条隐私红线芯片条
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(redlines.into_iter().map(|line| {
                        h_dir()
                            .px(px(8.0))
                            .py(px(3.5))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(5.0))
                            .items_center()
                            .child(lucide_svg("check", 11.5).text_color(pal.success))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(line),
                            )
                    })),
            )
    }

    pub(in crate::views::settings_view) fn render_global_exclusions_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("全局免打扰排除应用名单")),
                                    )
                                    .child(status_pill(
                                        pal.text_muted,
                                        i18n::tr_zh_fmt_str("{{count}} 个进程", &[("count", &format!("{}", self.global_exclusions.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("当以下进程位于前台时，自动静默全局热键与输入钩子（支持逗号 / 分号批量添加）")),
                            ),
                    )
                    .child(
                        std_button("pick-global-excl", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_COMPACT)
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("crosshair"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_window_picker_modal(
                                    "global_excl",
                                    i18n::tr_zh_str("选择全局免打扰排除进程"),
                                    cx,
                                );
                            })),
                    ),
            )
            .child(self.render_global_exclusions_body(pal, false, cx))
    }

    /// 供「常规设置」与「快捷键一览」共同复用的全局排除编辑体，杜绝双层套娃卡片
    pub(super) fn render_global_exclusions_body(
        &self,
        pal: GpuiPalette,
        show_inline_desc: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(px(10.0))
            .when(show_inline_desc, |col| {
                col.child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("当以下进程位于前台时，自动静默全局热键与输入钩子（支持逗号 / 分号批量添加）")),
                        )
                        .child(
                            std_button("pick-global-excl-inline", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_COMPACT)
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("crosshair"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_window_picker_modal(
                                        "global_excl",
                                        i18n::tr_zh_str("选择全局免打扰排除进程"),
                                        cx,
                                    );
                                })),
                        ),
                )
            })
            .child(
                h_dir()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::GlobalExcl)).cleanable(true)))
                    .child(
                        std_button("add-global-excl", i18n::tr_zh_str("添加排除进程"), BTN_H_STANDARD)
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let raw = this.lazy_input(super::LazyInputSlot::GlobalExcl).read(cx).value().to_string();
                                let tokens: Vec<String> = raw
                                    .split(|c| c == ',' || c == ';' || c == '，' || c == '；' || c == '\n')
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(String::from)
                                    .collect();
                                if tokens.is_empty() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请先输入要排除的进程名（支持逗号/分号批量输入，如 cs2.exe, valorant.exe）"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let mut added = 0usize;
                                for proc_name in tokens {
                                    if !this
                                        .global_exclusions
                                        .iter()
                                        .any(|p| p.eq_ignore_ascii_case(&proc_name))
                                    {
                                        this.global_exclusions.push(proc_name);
                                        added += 1;
                                    }
                                }
                                let next_list = this.global_exclusions.clone();
                                this.lazy_input(super::LazyInputSlot::GlobalExcl).update(cx, |s, cx| s.set_value("", window, cx));
                                this.invoke_host_action(
                                    "hotkey.setGlobalExclusions",
                                    json!({ "apps": next_list }),
                                    if added > 0 {
                                        i18n::tr_zh_fmt_str("已批量新增 {{added}} 个全局排除进程", &[("added", &format!("{}", added))])
                                    } else {
                                        i18n::tr_zh_str("所输入进程已在全局排除名单中")
                                    },
                                    cx,
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(if self.global_exclusions.is_empty() {
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh_str("暂无全局排除进程，可手动输入或点击从运行窗口 / 22 款常用软件预设中一键点选。"))
                    .into_any_element()
            } else {
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(self.global_exclusions.iter().enumerate().map(|(i, proc_name)| {
                        let p_rm = proc_name.clone();
                        h_dir()
                            .h(px(26.0))
                            .max_w(px(240.0))
                            .px(px(9.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(app_icon_badge(
                                get_cached_process_icon(proc_name),
                                "shield",
                                14.0,
                                pal.text_muted,
                            ))
                            .child(
                                truncated_text_with_tooltip(
                                    SharedString::from(format!("gexcl-name-{i}")),
                                    proc_name.clone(),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_primary,
                                )
                                .font_family(cached_mono_font_family()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-gexcl-{i}")))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .text_color(pal.text_muted)
                                    .hover(move |s| s.text_color(pal.danger))
                                    .child(lucide_svg("x", 11.5).text_color(pal.text_muted))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.global_exclusions.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                        let next = this.global_exclusions.clone();
                                        this.invoke_host_action(
                                            "hotkey.setGlobalExclusions",
                                            json!({ "apps": next }),
                                            i18n::tr_zh_fmt_str("已移出全局排除名单：{{p_rm}}", &[("p_rm", &format!("{}", p_rm))]),
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                    }))
                    .into_any_element()
            })
    }

}
