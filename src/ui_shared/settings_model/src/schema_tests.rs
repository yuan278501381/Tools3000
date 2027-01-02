    use super::*;

    /// 自动化契约守卫：确保 0 重复 ID、0 裸 config.set 猜键名、0 禁用营销字样、25 页完整覆盖
    #[test]
    fn schema_enforces_real_rpc_contracts_zero_geek_wording_and_24_pages() {
        assert_eq!(PAGES.len(), 25);
        assert!(find_page_by_id("workflows").is_some());
        assert!(find_page_by_id("backup").is_some());
        assert_eq!(find_setting_by_id("gen-act-config-io").unwrap().page_id, "backup");
        let todo_page = find_page_by_id("todo").unwrap();
        assert!(!todo_page.sub_fallback_zh.contains("SQLite"));
        assert!(!todo_page.sub_fallback_en.contains("SQLite"));
        assert!(!todo_page.sub_fallback_zh.contains("WAL"));

        let allowed_rpcs: HashSet<&str> = [
            "autoStart.set",
            "general.updateSettings",
            "capture.updateSettings",
            "recording.updateSettings",
            "ocr.updateSettings",
            "translate.updateSettings",
            "clipboard.updateSettings",
            "gesture.updateSettings",
            "hotcorner.updateSettings",
            "textExpander.updateSettings",
            "windowManager.updateSettings",
            "keyboardRemapper.updateSettings",
            "search.saveSettings",
            "dialog.updateConfig",
            "system.updateShellMenuConfig",
            "picasaViewer.updateSettings",
            "keycast.updateSettings",
            "spotlight.updateSettings",
            "screenAnnotator.updateSettings",
            "remote.updateSettings",
            "hotkey.rebind",
        ]
        .into_iter()
        .collect();

        let mut seen = HashSet::new();
        for def in SETTINGS_SCHEMA {
            assert!(seen.insert(def.id), "duplicate setting id: {}", def.id);
            assert!(find_page_by_id(def.page_id).is_some(), "unknown page {}", def.page_id);
            assert!(
                !def.fallback_zh.contains("极客") && !def.desc_fallback_zh.contains("极客"),
                "forbidden wording in {}",
                def.id
            );
            if !matches!(def.kind, ControlKind::ActionRow | ControlKind::InfoBanner) {
                assert!(
                    allowed_rpcs.contains(def.rpc_method),
                    "setting {} uses unregistered or raw RPC '{}'",
                    def.id,
                    def.rpc_method
                );
                assert_ne!(def.rpc_method, "config.set", "raw config.set forbidden in {}", def.id);
            }
            assert!(
                serde_json::from_str::<Value>(def.default_json).is_ok(),
                "invalid default_json in {}",
                def.id
            );
            // 校验 window_manager 所有非热键/非动作项严格带 settings. 前缀
            if def.domain == "window_manager" {
                assert!(
                    def.field_path.starts_with("settings."),
                    "window_manager setting {} must use 'settings.' prefix, got '{}'",
                    def.id,
                    def.field_path
                );
            }
            // 校验 FloatStepper 范围合法且真实区间与百分位区间不相交
            if def.kind == ControlKind::FloatStepper {
                assert!(def.min_val < def.max_val && def.step_val > 0, "invalid FloatStepper bounds in {}", def.id);
                let dft_f = default_value(def).as_f64().expect("FloatStepper default must be float");
                let min_f = float_stepper_from_hundredths(def.min_val);
                let max_f = float_stepper_from_hundredths(def.max_val);
                assert!(
                    dft_f >= min_f - 1e-6 && dft_f <= max_f + 1e-6,
                    "FloatStepper default {} out of range [{}, {}] in {}",
                    dft_f,
                    min_f,
                    max_f,
                    def.id
                );
            }
            if let Some(dep) = def.depends_on {
                assert!(
                    !dep.hint_zh.is_empty() && !dep.hint_en.is_empty(),
                    "setting {} dependency must provide both hint_zh and hint_en",
                    def.id
                );
                if !dep.parent_id.is_empty() {
                    assert!(
                        find_setting_by_id(dep.parent_id).is_some(),
                        "setting {} depends on unknown parent '{}'",
                        def.id,
                        dep.parent_id
                    );
                }
            }
        }
        assert!(SETTINGS_SCHEMA.len() >= 180, "expected full 24-page calibrated schema coverage");
    }

    #[test]
    fn dependency_engine_hides_unmet_children_promotes_active_clusters_and_reveals_modified_advanced() {
        let i18n = SettingsI18n::from_tag("zh-CN");
        let mut domains = HashMap::new();

        // 1. 默认 mp4_h264 下 GIF 选项被 Hide 隐藏，且不计入 hidden_advanced_count
        let rec_filter = QueryFilter {
            page_id: "capture",
            sub_tab: "recording",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Standard,
            page_advanced_expanded: false,
            sticky_ids: None,
        };
        let out_mp4 = query_settings(&domains, &i18n, &rec_filter);
        assert!(!out_mp4.primary_items.iter().any(|d| d.id == "rec-gif-loop"));

        // 2. 切换为 gif 后 GIF 选项立刻自动直显，同时音频项进入 Disabled 状态
        domains.insert("recording".into(), json!({ "format": "gif" }));
        let out_gif = query_settings(&domains, &i18n, &rec_filter);
        assert!(out_gif.primary_items.iter().any(|d| d.id == "rec-gif-loop"));
        let sys_audio = find_setting_by_id("rec-sys-audio").unwrap();
        assert!(matches!(evaluate_dependency(&domains, sys_audio), DependencyEval::Disabled(_)));

        // 3. 简洁模式下，修改某个高阶项后自动浮现到 primary_items
        domains.insert("general".into(), json!({ "logLevel": "debug" }));
        let gen_simple = QueryFilter {
            page_id: "general",
            sub_tab: "",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Simple,
            page_advanced_expanded: false,
            sticky_ids: None,
        };
        let out_gen = query_settings(&domains, &i18n, &gen_simple);
        assert!(out_gen.primary_items.iter().any(|d| d.id == "gen-log-level"));

        // 4. 企业水印策略锁定检测
        domains.insert("capture".into(), json!({ "watermarkPolicyForced": true }));
        assert!(is_setting_locked(&domains, find_setting_by_id("stu-wm-cap").unwrap()));
        assert!(is_setting_locked(&domains, find_setting_by_id("stu-wm-text").unwrap()));
    }

    #[test]
    fn forbidden_fictional_fields_are_removed() {
        assert!(find_setting_by_id("gen-beta").is_none());
        assert!(find_setting_by_id("stu-zpreset").is_none());
        assert!(find_setting_by_id("rm-bypass-fs").is_none());
        assert!(find_setting_by_id("rm-bypass-rem").is_none());
        assert!(find_setting_by_id("hc-tl").is_none());
        assert!(find_setting_by_id("hc-tr").is_none());
        assert!(find_setting_by_id("hc-bl").is_none());
        assert!(find_setting_by_id("hc-br").is_none());
        // 7 个重复模块总开关与冗余/双份输入框已统一清理
        for removed in [
            "dlg-enabled",
            "clip-enabled",
            "te-enabled",
            "rm-enabled",
            "kc-enabled",
            "spot-enabled",
            "rem-enabled",
            "clip-excl-apps",
            "srch-apps",
            "srch-bm",
            "dlg-type-exp",
        ] {
            assert!(
                find_setting_by_id(removed).is_none(),
                "removed setting '{removed}' must not exist in SETTINGS_SCHEMA"
            );
            assert_eq!(plugin_id_for_master_toggle(removed), None);
        }
    }

    #[test]
    fn structured_sub_tabs_content_formats_and_search_alignment_match_ssot() {
        // 1. 3 个重点页结构化双页签契约
        assert_eq!(default_sub_tab("dialog_enhancer"), "behavior");
        assert_eq!(default_sub_tab("clipboard"), "behavior");
        assert_eq!(default_sub_tab("keyboard_remapper"), "rules");
        let tabs_for = |pid: &str| -> Vec<&str> {
            PAGE_TABS
                .iter()
                .filter(|t| t.page_id == pid)
                .map(|t| t.id)
                .collect()
        };
        assert_eq!(tabs_for("dialog_enhancer"), vec!["behavior", "lists"]);
        assert_eq!(tabs_for("clipboard"), vec!["behavior", "privacy"]);
        assert_eq!(tabs_for("keyboard_remapper"), vec!["rules", "filters"]);
        // dialog_enhancer 全部项归入 behavior，clipboard 容量/媒体项归入 privacy
        for def in SETTINGS_SCHEMA.iter().filter(|d| d.page_id == "dialog_enhancer") {
            assert_eq!(def.tab_id, "behavior", "dialog_enhancer {} must be in behavior tab", def.id);
        }
        assert_eq!(find_setting_by_id("clip-max-items").unwrap().tab_id, "privacy");
        assert_eq!(find_setting_by_id("clip-max-days").unwrap().tab_id, "privacy");
        assert_eq!(find_setting_by_id("clip-hk-main").unwrap().tab_id, "behavior");
        assert_eq!(
            SETTINGS_SCHEMA.iter().filter(|d| d.page_id == "keyboard_remapper").count(),
            0
        );

        // 2. 搜索页分类含 "system"，排序预设与搜索窗 1:1 对齐
        let srch_cat = find_setting_by_id("srch-def-cat").unwrap();
        assert!(srch_cat.choices.iter().any(|c| c.value == "system"));
        let srch_rank = find_setting_by_id("srch-ranking").unwrap();
        let rank_pairs: Vec<(&str, &str, &str)> = srch_rank
            .choices
            .iter()
            .map(|c| (c.value, c.fallback_zh, c.fallback_en))
            .collect();
        assert_eq!(
            rank_pairs,
            vec![
                ("balanced_frecency", "启动器优先", "Launcher First"),
                ("files_first", "文件优先", "Files First"),
                ("launcher_first", "书签与开发", "Bookmarks & Dev"),
            ]
        );

        // 3. 153+ 内置全文检索格式单一事实源 0 重复且覆盖完整
        let mut seen = HashSet::new();
        for cat in SEARCH_CONTENT_FORMAT_CATEGORIES {
            assert!(!cat.label_key.is_empty());
            assert!(!cat.label_zh.is_empty());
            assert!(!cat.label_en.is_empty());
            for &ext in cat.extensions {
                assert!(seen.insert(ext), "duplicate content format extension: {ext}");
            }
        }
        assert_eq!(seen.len(), builtin_content_format_count());
        assert!(seen.len() >= 153, "expected >=153 built-in formats, got {}", seen.len());
        for must_have in ["ch", "pld", "prc", "fnc", "trg", "ofd", "wgsl", "json5", "xmind", "dwg", "cdr", "wps", "et", "dps"] {
            assert!(seen.contains(must_have), "missing expected content format .{must_have}");
        }
    }

    #[test]
    fn query_settings_minimum_folding_benefit_guard_promotes_tiny_advanced_sets() {
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");

        // search/service 在 Standard 下原本仅藏 1 项 (srch-keep-win)，护栏直接提升直显，隐藏数归 0
        let svc_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "service",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert_eq!(svc_std.hidden_advanced_count, 0);
        assert!(svc_std.advanced_items.is_empty());
        assert!(svc_std.primary_items.iter().any(|d| d.id == "srch-keep-win"));

        // search/integration 在 Standard 下仅藏 1 项 (srch-ev-compat)，护栏提升直显
        let int_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "integration",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert_eq!(int_std.hidden_advanced_count, 0);
        assert!(int_std.primary_items.iter().any(|d| d.id == "srch-ev-compat"));

        // dialog_enhancer/behavior 在 Standard 下仅藏 1 项 (dlg-type-dlg)，护栏提升直显；重复的 dlg-type-exp 已移除
        let dlg_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "dialog_enhancer",
                sub_tab: "behavior",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert_eq!(dlg_std.hidden_advanced_count, 0);
        assert!(dlg_std.primary_items.iter().any(|d| d.id == "dlg-type-dlg"));
        assert!(find_setting_by_id("dlg-type-exp").is_none());

        // general 在 Standard 下待藏 4 项 (>= 3)，仍保持渐进折叠
        let gen_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert!(gen_std.hidden_advanced_count >= 3);
    }

    #[test]
    fn float_stepper_serializes_and_tracks_modified_accurately() {
        let zoom_def = find_setting_by_id("spot-zoom-lvl").unwrap();
        assert_eq!(zoom_def.kind, ControlKind::FloatStepper);

        // 百分位整数 250 -> 2.5 浮点
        let (m1, p1) = build_domain_update_rpc(zoom_def, json!(250)).unwrap();
        assert_eq!(m1, "spotlight.updateSettings");
        assert!((p1["zoomLevel"].as_f64().unwrap() - 2.5).abs() < 1e-6);

        // 真实浮点 1.75 -> 1.75 浮点
        let (_, p2) = build_domain_update_rpc(zoom_def, json!(1.75)).unwrap();
        assert!((p2["zoomLevel"].as_f64().unwrap() - 1.75).abs() < 1e-6);

        // 水印透明度：百分位 28 -> 0.28，真实浮点 0.16 -> 0.16
        let wm_opa = find_setting_by_id("stu-wm-opa").unwrap();
        assert_eq!(wm_opa.kind, ControlKind::FloatStepper);
        let (_, p_opa) = build_domain_update_rpc(wm_opa, json!(28)).unwrap();
        assert!((p_opa["watermarkOpacity"].as_f64().unwrap() - 0.28).abs() < 1e-6);

        let mut domains = HashMap::new();
        domains.insert("spotlight".to_string(), json!({ "zoomLevel": 2.0 }));
        assert!(!is_modified(&domains, zoom_def));
        domains.insert("spotlight".to_string(), json!({ "zoomLevel": 2.25 }));
        assert!(is_modified(&domains, zoom_def));

        let trail_w = find_setting_by_id("gst-trail-w").unwrap();
        assert_eq!(trail_w.kind, ControlKind::FloatStepper);
        let (_, p_tw) = build_domain_update_rpc(trail_w, json!(350)).unwrap();
        assert!((p_tw["trailWidth"].as_f64().unwrap() - 3.5).abs() < 1e-6);
    }

    #[test]
    fn choice_auto_serializes_integers_floats_and_strings_by_default_type() {
        let wm_mode = find_setting_by_id("stu-wm-mode").unwrap();
        let (m, p) = build_domain_update_rpc(wm_mode, json!("1")).unwrap();
        assert_eq!(m, "capture.updateSettings");
        assert_eq!(p, json!({ "watermarkMode": 1 }));

        let stu_zmode = find_setting_by_id("stu-zmode").unwrap();
        let (_, p) = build_domain_update_rpc(stu_zmode, json!("2")).unwrap();
        assert_eq!(p, json!({ "studioZoomMode": 2 }));

        let rec_cd = find_setting_by_id("rec-countdown").unwrap();
        let (_, p) = build_domain_update_rpc(rec_cd, json!("5")).unwrap();
        assert_eq!(p, json!({ "countdownSeconds": 5 }));

        let gif_loop = find_setting_by_id("rec-gif-loop").unwrap();
        let (_, p) = build_domain_update_rpc(gif_loop, json!("-1")).unwrap();
        assert_eq!(p, json!({ "gifLoopCount": -1 }));

        let log_days = find_setting_by_id("gen-log-days").unwrap();
        let (_, p) = build_domain_update_rpc(log_days, json!("30")).unwrap();
        assert_eq!(p, json!({ "logRetentionDays": 30 }));

        let outline = find_setting_by_id("gst-trail-outline").unwrap();
        let (_, p) = build_domain_update_rpc(outline, json!("2.5")).unwrap();
        assert!((p["trailOutlineWidth"].as_f64().unwrap() - 2.5).abs() < 1e-6);

        let picasa_zoom = find_setting_by_id("pic-zoom").unwrap();
        let (_, p) = build_domain_update_rpc(picasa_zoom, json!("200")).unwrap();
        assert_eq!(p, json!({ "defaultZoomMode": "200" }));
    }

    #[test]
    fn rpc_builders_handle_hotkeys_autostart_window_manager_and_shell_menu_context() {
        // 1. hotkey.rebind
        let tr_sel = find_setting_by_id("tr-hk-quick").unwrap();
        assert_eq!(tr_sel.hotkey_or_action, "Translate Selection");
        let (m, p) = build_domain_update_rpc(tr_sel, json!("Alt+X")).unwrap();
        assert_eq!(m, "hotkey.rebind");
        assert_eq!(p, json!({ "name": "Translate Selection", "hotkey": "Alt+X" }));

        let ws_hk = find_setting_by_id("wm-hk-ws-hub").unwrap();
        assert_eq!(ws_hk.hotkey_or_action, "WindowKit: Open Workspace Hub");
        let (m, p) = build_domain_update_rpc(ws_hk, json!("Alt+W")).unwrap();
        assert_eq!(m, "hotkey.rebind");
        assert_eq!(p, json!({ "name": "WindowKit: Open Workspace Hub", "hotkey": "Alt+W" }));

        // 2. autoStart.set
        let auto_start = find_setting_by_id("gen-autostart").unwrap();
        let (m, p) = build_domain_update_rpc(auto_start, json!(true)).unwrap();
        assert_eq!(m, "autoStart.set");
        assert_eq!(p, json!({ "enabled": true }));

        // 3. windowManager.updateSettings 嵌套 {"settings": {...}}
        let snap_en = find_setting_by_id("wm-snap-en").unwrap();
        let (m, p) = build_domain_update_rpc(snap_en, json!(true)).unwrap();
        assert_eq!(m, "windowManager.updateSettings");
        assert_eq!(p, json!({ "settings": { "features": { "snapZones": true } } }));

        let ws_unrel = find_setting_by_id("wm-ws-unrel").unwrap();
        let (m, p) = build_domain_update_rpc(ws_unrel, json!("minimize")).unwrap();
        assert_eq!(m, "windowManager.updateSettings");
        assert_eq!(p, json!({ "settings": { "workspaces": { "unrelatedAction": "minimize" } } }));

        // 4. system.updateShellMenuConfig 上下文整包合并防覆写
        let mut domains = HashMap::new();
        domains.insert("file_locksmith".to_string(), json!({ "enabled": true, "shiftOnly": true }));
        let fl_shift = find_setting_by_id("fl-shift").unwrap();
        let (m, p) = build_domain_update_rpc_with_context(&domains, fl_shift, json!(false)).unwrap();
        assert_eq!(m, "system.updateShellMenuConfig");
        assert_eq!(p, json!({ "enabled": true, "shiftOnly": false }));

        domains.insert("file_locksmith".to_string(), json!({ "enabled": false, "shiftOnly": false }));
        let fl_en = find_setting_by_id("fl-ctx-en").unwrap();
        let (m, p) = build_domain_update_rpc_with_context(&domains, fl_en, json!(true)).unwrap();
        assert_eq!(m, "system.updateShellMenuConfig");
        assert_eq!(p, json!({ "enabled": true, "shiftOnly": false }));
    }

    #[test]
    fn calibrated_domain_contracts_match_cpp_backend() {
        // Translate 语言代码对齐 zh-Hans / zh-Hant
        let tr_target = find_setting_by_id("tr-target").unwrap();
        assert_eq!(default_value(tr_target), json!("zh-Hans"));
        assert!(tr_target.choices.iter().any(|c| c.value == "zh-Hans"));
        assert!(tr_target.choices.iter().any(|c| c.value == "zh-Hant"));
        assert!(!tr_target.choices.iter().any(|c| c.value == "zh-CN"));

        // Clipboard 热键名与百万级/无限制上限及图片磁盘配额契约
        assert_eq!(find_setting_by_id("clip-hk-qrec").unwrap().hotkey_or_action, "Toggle Paste Queue Recording");
        assert_eq!(find_setting_by_id("clip-hk-qfill").unwrap().hotkey_or_action, "Paste Queue Auto-Fill Tab");
        let clip_max = find_setting_by_id("clip-max-items").unwrap();
        assert_eq!((clip_max.min_val, clip_max.max_val), (0, 1_000_000));
        assert_eq!(default_value(clip_max), json!(5000));
        let clip_img_quota = find_setting_by_id("clip-max-img-storage").expect("clip-max-img-storage must exist");
        assert_eq!(clip_img_quota.field_path, "maxImageStorageMb");
        assert_eq!((clip_img_quota.min_val, clip_img_quota.max_val), (0, 51200));
        assert_eq!(default_value(clip_img_quota), json!(1024));

        // Search memoryMode / folder hotkey / maxResults
        let srch_mem = find_setting_by_id("srch-mem-mode").unwrap();
        assert_eq!(default_value(srch_mem), json!("idle_trim"));
        let mem_vals: Vec<&str> = srch_mem.choices.iter().map(|c| c.value).collect();
        assert_eq!(mem_vals, vec!["full_resident", "idle_trim", "idle_stop"]);
        assert_eq!(find_setting_by_id("srch-hk-folder").unwrap().hotkey_or_action, "Search In Current Folder");
        assert_eq!(default_value(find_setting_by_id("srch-max").unwrap()), json!(0));

        // Dialog ribbonPosition 4 方位
        let dlg_pos = find_setting_by_id("dlg-rib-pos").unwrap();
        assert_eq!(default_value(dlg_pos), json!("top-right"));
        let pos_vals: Vec<&str> = dlg_pos.choices.iter().map(|c| c.value).collect();
        assert_eq!(pos_vals, vec!["top-right", "top-center", "bottom-right", "bottom-center"]);

        // Picasa 8 档缩放 + 2 档窗口模式 + domain="picasa"
        let pic_zoom = find_setting_by_id("pic-zoom").unwrap();
        assert_eq!(pic_zoom.domain, "picasa");
        assert_eq!(default_value(pic_zoom), json!("auto_dpi"));
        assert_eq!(pic_zoom.choices.len(), 8);
        let pic_win = find_setting_by_id("pic-win").unwrap();
        assert_eq!(pic_win.domain, "picasa");
        assert_eq!(default_value(pic_win), json!("overlay"));

        // Keycast 双开关、键盘依赖链与范围默认值
        assert_eq!(default_value(find_setting_by_id("kc-show-keyboard").unwrap()), json!(true));
        assert_eq!(default_value(find_setting_by_id("kc-show-mouse").unwrap()), json!(true));
        let kc_font = find_setting_by_id("kc-fontsize").unwrap();
        assert_eq!((kc_font.min_val, kc_font.max_val), (12, 64));
        assert_eq!(default_value(kc_font), json!(36));
        assert_eq!(default_value(find_setting_by_id("kc-duration").unwrap()), json!(2500));
        assert_eq!(default_value(find_setting_by_id("kc-opacity").unwrap()), json!(80));
        assert_eq!(default_value(find_setting_by_id("kc-fn").unwrap()), json!(false));
        let mut kc_doms = HashMap::new();
        kc_doms.insert("keycast".to_string(), json!({ "showKeyboard": false, "showMouse": true }));
        assert!(matches!(evaluate_dependency(&kc_doms, find_setting_by_id("kc-filter").unwrap()), DependencyEval::Disabled(_)));
        assert_eq!(evaluate_dependency(&kc_doms, find_setting_by_id("kc-fn").unwrap()), DependencyEval::Hidden);
        assert!(matches!(evaluate_dependency(&kc_doms, find_setting_by_id("kc-merge").unwrap()), DependencyEval::Disabled(_)));
        assert_eq!(evaluate_dependency(&kc_doms, find_setting_by_id("kc-show-mouse").unwrap()), DependencyEval::Met);

        // Spotlight 已去重（模式/波纹/轨迹由可视化工作台呈现），保留热键与域级联动校验
        assert!(find_setting_by_id("spot-mode").is_none());
        assert!(find_setting_by_id("spot-ripple-style").is_none());
        assert!(find_setting_by_id("spot-trail-style").is_none());
        assert_eq!(find_setting_by_id("spot-hk-trigger").unwrap().hotkey_or_action, "Toggle Spotlight");
        assert!(find_setting_by_id("rm-caps-en").is_none());
        assert!(find_setting_by_id("tr-free-primary").is_none());
        assert!(find_setting_by_id("rec-act-start").is_none());
        assert_eq!(find_setting_by_id("srch-mem-mode").unwrap().tab_id, "service");
        let todo_open = find_setting_by_id("todo-hk-open").unwrap();
        assert_eq!(todo_open.hotkey_or_action, "Open To Do");
        assert!(todo_open.desc_fallback_zh.contains("Alt+Shift+D"));
        assert!(!todo_open.desc_fallback_zh.contains("Alt+T"));
        assert_eq!(
            find_setting_by_id("cap-hk-quick-fullscreen").unwrap().hotkey_or_action,
            "Quick Fullscreen Capture"
        );
        assert_eq!(
            find_setting_by_id("cap-hk-quick-window").unwrap().hotkey_or_action,
            "Quick Window Capture"
        );

        // General 语言 17 项 (auto + 16 语种) & 托盘 8 功能
        assert_eq!(find_setting_by_id("gen-language").unwrap().choices.len(), 17);
        assert_eq!(find_setting_by_id("gen-tray-feature").unwrap().choices.len(), 8);

        // #247 贴图阴影开关 + #230 重启保留截图历史 + #246 剪贴板去重与粘贴置顶 + OCR Shift 静默复制提示
        let pin_shadow = find_setting_by_id("cap-pin-shadow").expect("cap-pin-shadow must exist");
        assert_eq!(pin_shadow.domain, "capture");
        assert_eq!(pin_shadow.field_path, "pinShowShadow");
        assert_eq!(pin_shadow.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(pin_shadow), json!(true));
        let (m, p) = build_domain_update_rpc(pin_shadow, json!(false)).unwrap();
        assert_eq!((m.as_str(), p), ("capture.updateSettings", json!({ "pinShowShadow": false })));

        let persist_hist = find_setting_by_id("cap-persist-history").expect("cap-persist-history must exist");
        assert_eq!(persist_hist.domain, "capture");
        assert_eq!(persist_hist.field_path, "persistHistory");
        assert_eq!(persist_hist.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(persist_hist), json!(true));

        let restore_pins = find_setting_by_id("cap-restore-pins").expect("cap-restore-pins must exist");
        assert_eq!((restore_pins.domain, restore_pins.field_path, restore_pins.rpc_method), ("capture", "restorePinsOnStartup", "capture.updateSettings"));
        assert_eq!(default_value(restore_pins), json!(true));
        let (m, p) = build_domain_update_rpc(restore_pins, json!(false)).unwrap();
        assert_eq!((m.as_str(), p), ("capture.updateSettings", json!({ "restorePinsOnStartup": false })));
        let en_i18n = SettingsI18n::from_tag("en");
        assert_eq!(en_i18n.translate_zh(restore_pins.fallback_zh), restore_pins.fallback_en);
        assert_eq!(en_i18n.translate_zh(restore_pins.desc_fallback_zh), restore_pins.desc_fallback_en);

        let clip_dedup = find_setting_by_id("clip-dedup").expect("clip-dedup must exist");
        assert_eq!(clip_dedup.domain, "clipboard");
        assert_eq!(clip_dedup.field_path, "dedupEnabled");
        assert_eq!(clip_dedup.rpc_method, "clipboard.updateSettings");
        assert_eq!(default_value(clip_dedup), json!(true));

        let clip_promote = find_setting_by_id("clip-promote-paste").expect("clip-promote-paste must exist");
        assert_eq!(clip_promote.domain, "clipboard");
        assert_eq!(clip_promote.field_path, "promoteOnPaste");
        assert_eq!(clip_promote.rpc_method, "clipboard.updateSettings");
        assert_eq!(default_value(clip_promote), json!(false));

        // #259 OCR 默认换行处理 + PR #238 Alt 边缘吸附 + #217 屏幕实时画图热键/荧光笔不透明度
        let ocr_lb = find_setting_by_id("ocr-line-break-mode").expect("ocr-line-break-mode must exist");
        assert_eq!(ocr_lb.domain, "ocr");
        assert_eq!(ocr_lb.field_path, "lineBreakMode");
        assert_eq!(default_value(ocr_lb), json!("preserve"));
        assert_eq!(ocr_lb.choices.len(), 3);

        let wm_edges = find_setting_by_id("wm-altdrag-edges").expect("wm-altdrag-edges must exist");
        assert_eq!(wm_edges.field_path, "settings.altDrag.snapToEdges");
        assert_eq!(default_value(wm_edges), json!(true));

        assert_eq!(
            find_setting_by_id("spot-hk-annotator").unwrap().hotkey_or_action,
            "Toggle Screen Annotator"
        );
        let hl_opa = find_setting_by_id("spot-annotator-hl-opacity").expect("spot-annotator-hl-opacity must exist");
        assert_eq!(hl_opa.domain, "screenAnnotator");
        assert_eq!(hl_opa.field_path, "highlighterOpacity");
        assert_eq!(default_value(hl_opa), json!(0.36));

        let ocr_pres = find_setting_by_id("ocr-pres").expect("ocr-pres must exist");
        assert!(ocr_pres.desc_fallback_zh.contains("Shift"));
    }

    #[test]
    fn view_mode_filters_detail_levels_without_touching_plugins() {
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh");
        let simple = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Simple,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        let standard = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        let advanced = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Advanced,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert!(simple.primary_items.len() < standard.primary_items.len());
        assert!(standard.primary_items.len() < advanced.primary_items.len());
        assert_eq!(advanced.hidden_advanced_count, 0);
        assert!(simple.hidden_advanced_count > 0);
    }

    #[test]
    fn sidebar_hides_disabled_core_modules_strictly() {
        let mut active = HashSet::new();
        active.insert("capture".to_string());
        let todo_page = find_page_by_id("todo").unwrap();
        assert_eq!(todo_page.category, PageCategory::CoreTools);
        assert_eq!(todo_page.requires_plugin, Some("todo"));

        assert!(is_page_visible_in_sidebar(find_page_by_id("general").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("workflows").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("capture").unwrap(), &active));
        assert!(!is_page_visible_in_sidebar(todo_page, &active));
        assert!(!is_page_visible_in_sidebar(find_page_by_id("gesture").unwrap(), &active));
        assert!(!is_page_visible_in_sidebar(find_page_by_id("spotlight").unwrap(), &active));

        active.insert("todo".to_string());
        assert!(is_page_visible_in_sidebar(todo_page, &active));
    }

    #[test]
    fn is_modified_compares_numbers_and_booleans_accurately() {
        let mut domains = HashMap::new();
        let def_int = find_setting_by_id("clip-max-items").unwrap();
        assert!(!is_modified(&domains, def_int));
        domains.insert("clipboard".to_string(), json!({ "maxItems": 5000 }));
        assert!(!is_modified(&domains, def_int));
        domains.insert("clipboard".to_string(), json!({ "maxItems": 1000 }));
        assert!(is_modified(&domains, def_int));
        assert_eq!(count_modified_settings(&domains), 1);
    }

    #[test]
    fn region_history_cycle_key_choices_match_cpp_capture_whitelist() {
        let def = find_setting_by_id("cap-reg-key").expect("cap-reg-key must exist");
        let vals: Vec<&str> = def.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["R", "`", "F2", "F4", ""]);
    }

    #[test]
    fn gesture_campaign2_schema_contracts_and_segmented_choice_limits() {
        let hud_pos = find_setting_by_id("gst-hud-pos").expect("gst-hud-pos must exist");
        assert_eq!(hud_pos.page_id, "gesture");
        assert_eq!(hud_pos.tab_id, "appearance");
        assert_eq!(hud_pos.domain, "gesture");
        assert_eq!(hud_pos.field_path, "hudPosition");
        assert_eq!(hud_pos.rpc_method, "gesture.updateSettings");
        assert_eq!(default_value(hud_pos), json!("bottom"));
        let hud_vals: Vec<&str> = hud_pos.choices.iter().map(|c| c.value).collect();
        assert_eq!(hud_vals, vec!["bottom", "center", "cursor"]);
        let (m, p) = build_domain_update_rpc(hud_pos, json!("cursor")).unwrap();
        assert_eq!((m.as_str(), p), ("gesture.updateSettings", json!({ "hudPosition": "cursor" })));
        // 核验短标签在中文与英文均满足居右 Segmented Control 阈值（<=4 项，单项 <=20，总宽 <=54）
        for is_zh in [true, false] {
            let mut max_u = 0usize;
            let mut sum_u = 0usize;
            for opt in hud_pos.choices {
                let s = if is_zh { opt.fallback_zh } else { opt.fallback_en };
                let u: usize = s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
                max_u = max_u.max(u);
                sum_u += u;
            }
            assert!(max_u <= 20 && sum_u <= 54, "gst-hud-pos labels must stay inline segmented");
        }

        let rocker = find_setting_by_id("gst-rocker").expect("gst-rocker must exist");
        assert_eq!(rocker.page_id, "gesture");
        assert_eq!(rocker.tab_id, "algorithm");
        assert_eq!(rocker.field_path, "enableRockerGestures");
        assert_eq!(default_value(rocker), json!(true));
        let (m, p) = build_domain_update_rpc(rocker, json!(true)).unwrap();
        assert_eq!((m.as_str(), p), ("gesture.updateSettings", json!({ "enableRockerGestures": true })));

        let bypass_mod = find_setting_by_id("gst-bypass-mod").expect("gst-bypass-mod must exist");
        assert_eq!(bypass_mod.page_id, "gesture");
        assert_eq!(bypass_mod.tab_id, "algorithm");
        assert_eq!(bypass_mod.field_path, "bypassModifier");
        assert_eq!(default_value(bypass_mod), json!("none"));
        let mod_vals: Vec<&str> = bypass_mod.choices.iter().map(|c| c.value).collect();
        assert_eq!(mod_vals, vec!["none", "alt", "shift", "ctrl"]);
        let (m, p) = build_domain_update_rpc(bypass_mod, json!("alt")).unwrap();
        assert_eq!((m.as_str(), p), ("gesture.updateSettings", json!({ "bypassModifier": "alt" })));
    }

    #[test]
    fn capture_campaign3_schema_contracts_match_cpp_backend() {
        let delay = find_setting_by_id("cap-delay-secs").expect("cap-delay-secs must exist");
        assert_eq!(delay.page_id, "capture");
        assert_eq!(delay.tab_id, "screenshot");
        assert_eq!(delay.level, SettingLevel::Standard);
        assert_eq!(delay.kind, ControlKind::IntStepper);
        assert_eq!(delay.domain, "capture");
        assert_eq!(delay.field_path, "captureDelaySeconds");
        assert_eq!(delay.rpc_method, "capture.updateSettings");
        assert_eq!((delay.min_val, delay.max_val, delay.step_val), (1, 10, 1));
        assert_eq!(default_value(delay), json!(3));
        let (m, p) = build_domain_update_rpc(delay, json!(5)).unwrap();
        assert_eq!((m.as_str(), p), ("capture.updateSettings", json!({ "captureDelaySeconds": 5 })));

        let tmpl = find_setting_by_id("cap-filename-tmpl").expect("cap-filename-tmpl must exist");
        assert_eq!(tmpl.page_id, "capture");
        assert_eq!(tmpl.tab_id, "screenshot");
        assert_eq!(tmpl.level, SettingLevel::Standard);
        assert_eq!(tmpl.kind, ControlKind::TextInput);
        assert_eq!(tmpl.domain, "capture");
        assert_eq!(tmpl.field_path, "filenameTemplate");
        assert_eq!(tmpl.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(tmpl), json!("Tools3000_{datetime}"));
        let (m, p) = build_domain_update_rpc(tmpl, json!("Shot_{date}_{app}_{seq}")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("capture.updateSettings", json!({ "filenameTemplate": "Shot_{date}_{app}_{seq}" }))
        );

        let saveas_tmpl = find_setting_by_id("cap-saveas-tmpl").expect("cap-saveas-tmpl must exist");
        assert_eq!(saveas_tmpl.page_id, "capture");
        assert_eq!(saveas_tmpl.tab_id, "screenshot");
        assert_eq!(saveas_tmpl.level, SettingLevel::Standard);
        assert_eq!(saveas_tmpl.kind, ControlKind::TextInput);
        assert_eq!(saveas_tmpl.domain, "capture");
        assert_eq!(saveas_tmpl.field_path, "saveAsFilenameTemplate");
        assert_eq!(saveas_tmpl.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(saveas_tmpl), json!(""));
        let (m, p) = build_domain_update_rpc(saveas_tmpl, json!("")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("capture.updateSettings", json!({ "saveAsFilenameTemplate": "" }))
        );

        let hk_delayed = find_setting_by_id("cap-hk-delayed").expect("cap-hk-delayed must exist");
        assert_eq!(hk_delayed.page_id, "capture");
        assert_eq!(hk_delayed.tab_id, "screenshot");
        assert_eq!(hk_delayed.kind, ControlKind::HotkeyRow);
        assert_eq!(hk_delayed.hotkey_or_action, "Delayed Capture");
        let (m, p) = build_domain_update_rpc(hk_delayed, json!("Ctrl+Shift+F1")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("hotkey.rebind", json!({ "name": "Delayed Capture", "hotkey": "Ctrl+Shift+F1" }))
        );

        let hk_undo = find_setting_by_id("cap-hk-pin-undo").expect("cap-hk-pin-undo must exist");
        assert_eq!(hk_undo.page_id, "capture");
        assert_eq!(hk_undo.tab_id, "pin_region");
        assert_eq!(hk_undo.kind, ControlKind::HotkeyRow);
        assert_eq!(hk_undo.hotkey_or_action, "Pin Undo Close");
        let (m, p) = build_domain_update_rpc(hk_undo, json!("Shift+F3")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("hotkey.rebind", json!({ "name": "Pin Undo Close", "hotkey": "Shift+F3" }))
        );
    }

    #[test]
    fn translate_and_vlm_campaign4_schema_contracts_match_unified_spec() {
        let provider = find_setting_by_id("tr-provider").expect("tr-provider must exist");
        let pvals: Vec<&str> = provider.choices.iter().map(|c| c.value).collect();
        assert_eq!(pvals, vec!["free_auto", "openai", "deepl", "claude"]);
        assert_eq!(default_value(provider), json!("openai"));
        assert_eq!(provider.domain, "translate");
        assert_eq!(provider.rpc_method, "translate.updateSettings");

        let claude_url = find_setting_by_id("tr-claude-url").expect("tr-claude-url must exist");
        assert_eq!(claude_url.field_path, "claudeBaseUrl");
        assert_eq!(default_value(claude_url), json!("https://api.anthropic.com/v1"));

        let claude_model = find_setting_by_id("tr-claude-model").expect("tr-claude-model must exist");
        assert_eq!(claude_model.field_path, "claudeModel");
        assert_eq!(default_value(claude_model), json!("claude-3-5-haiku-latest"));

        let claude_key = find_setting_by_id("tr-claude-key").expect("tr-claude-key must exist");
        assert_eq!(claude_key.field_path, "claudeApiKey");

        let preset = find_setting_by_id("tr-prompt-preset").expect("tr-prompt-preset must exist");
        let presets: Vec<&str> = preset.choices.iter().map(|c| c.value).collect();
        assert_eq!(presets, vec!["accurate", "academic", "natural", "code", "polish", "custom"]);
        assert_eq!(default_value(preset), json!("accurate"));

        let custom_prompt = find_setting_by_id("tr-custom-prompt").expect("tr-custom-prompt must exist");
        assert_eq!(custom_prompt.field_path, "customSystemPrompt");

        let glossary = find_setting_by_id("tr-glossary").expect("tr-glossary must exist");
        assert_eq!(glossary.field_path, "glossaryText");

        let sel_icon = find_setting_by_id("tr-sel-icon").expect("tr-sel-icon must exist");
        assert_eq!(sel_icon.field_path, "selectionIconEnabled");
        assert_eq!(default_value(sel_icon), json!(false));

        let sel_bl = find_setting_by_id("tr-sel-blacklist").expect("tr-sel-blacklist must exist");
        assert_eq!(sel_bl.field_path, "selectionIconBlacklist");

        let triple_sp = find_setting_by_id("tr-triple-space").expect("tr-triple-space must exist");
        assert_eq!(triple_sp.field_path, "tripleSpaceTranslateEnabled");
        assert_eq!(default_value(triple_sp), json!(false));

        // 旧双轨死开关 ocr-vlm-enable / ocr-vlm-model 已物理移除（统一收敛至 ocr.customVlmEnabled/Model）
        assert!(find_setting_by_id("ocr-vlm-enable").is_none());
        assert!(find_setting_by_id("ocr-vlm-model").is_none());

        let hk_open = find_setting_by_id("tr-hk-open-win").expect("tr-hk-open-win must exist");
        assert_eq!(hk_open.kind, ControlKind::HotkeyRow);
        assert_eq!(hk_open.hotkey_or_action, "Open Translator");
        let (m, p) = build_domain_update_rpc(hk_open, json!("Alt+Shift+T")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("hotkey.rebind", json!({ "name": "Open Translator", "hotkey": "Alt+Shift+T" }))
        );

        // 验证依赖显隐：默认情况下 claude / custom prompt / blacklist 自动隐藏
        let mut domains = HashMap::new();
        assert_eq!(evaluate_dependency(&domains, claude_url), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, custom_prompt), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, sel_bl), DependencyEval::Hidden);

        domains.insert(
            "translate".to_string(),
            json!({
                "provider": "claude",
                "promptPreset": "custom",
                "selectionIconEnabled": true
            }),
        );
        assert_eq!(evaluate_dependency(&domains, claude_url), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, custom_prompt), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, sel_bl), DependencyEval::Met);
    }

    #[test]
    fn count_modified_settings_for_page_isolates_page_and_sub_tab_accurately() {
        let mut domains = HashMap::new();
        // 仅修改通用设置中的日志级别，绝不能污染 todo / about / performance 等其他页面
        domains.insert("general".to_string(), json!({ "logLevel": "debug" }));
        assert!(count_modified_settings(&domains) >= 1);
        assert_eq!(count_modified_settings_for_page(&domains, "general", ""), 1);
        assert_eq!(count_modified_settings_for_page(&domains, "todo", ""), 0);
        assert_eq!(count_modified_settings_for_page(&domains, "about", ""), 0);
        assert_eq!(count_modified_settings_for_page(&domains, "performance", ""), 0);

        // 验证多子页签页面（ocr: recognize vs translate）按子页签严格隔离计数
        domains.insert("translate".to_string(), json!({ "provider": "claude" }));
        assert_eq!(count_modified_settings_for_page(&domains, "ocr", "recognize"), 0);
        assert!(count_modified_settings_for_page(&domains, "ocr", "translate") >= 1);
    }

    #[test]
    fn snap_zones_scroll_wheel_switch_layout_schema_contract_and_i18n() {
        let def = find_setting_by_id("wm-sz-wheel-layout")
            .expect("wm-sz-wheel-layout must exist in schema");
        assert_eq!(def.page_id, "window_manager");
        assert_eq!(def.tab_id, "snap_zones");
        assert_eq!(def.level, SettingLevel::Standard);
        assert_eq!(def.kind, ControlKind::Toggle);
        assert_eq!(def.domain, "window_manager");
        assert_eq!(def.field_path, "settings.snapZones.scrollWheelSwitchLayout");
        assert_eq!(def.rpc_method, "windowManager.updateSettings");
        assert_eq!(default_value(def), json!(true));

        let (method, payload) = build_domain_update_rpc(def, json!(false)).unwrap();
        assert_eq!(method, "windowManager.updateSettings");
        assert_eq!(
            payload,
            json!({ "settings": { "snapZones": { "scrollWheelSwitchLayout": false } } })
        );

        // 验证 16 语种词典精确反查（确保非中文语种绝不静默回退中文）
        let en = SettingsI18n::from_tag("en");
        assert_eq!(
            en.translate_zh(def.fallback_zh),
            "Scroll Wheel to Switch Layout While Dragging"
        );
        assert_eq!(
            en.translate_zh(def.desc_fallback_zh),
            "Scroll the mouse wheel while the snap overlay is active to cycle layouts on the current monitor"
        );
        let ja = SettingsI18n::from_tag("ja");
        assert_ne!(ja.translate_zh(def.fallback_zh), def.fallback_zh);
        let ar = SettingsI18n::from_tag("ar");
        assert_ne!(ar.translate_zh(def.fallback_zh), def.fallback_zh);
    }

    #[test]
    fn search_stop_service_on_exit_and_idle_stop_min_schema_contract() {
        let stop_on_exit = find_setting_by_id("srch-stop-on-exit")
            .expect("srch-stop-on-exit must exist in schema");
        assert_eq!(stop_on_exit.page_id, "search");
        assert_eq!(stop_on_exit.tab_id, "service");
        assert_eq!(stop_on_exit.level, SettingLevel::Standard);
        assert_eq!(stop_on_exit.kind, ControlKind::Toggle);
        assert_eq!(stop_on_exit.domain, "search");
        assert_eq!(stop_on_exit.field_path, "stopServiceOnExit");
        assert_eq!(stop_on_exit.rpc_method, "search.saveSettings");
        assert_eq!(default_value(stop_on_exit), json!(false));

        let (method, payload) = build_domain_update_rpc(stop_on_exit, json!(true)).unwrap();
        assert_eq!(method, "search.saveSettings");
        assert_eq!(payload, json!({ "stopServiceOnExit": true }));

        let stop_min = find_setting_by_id("srch-stop-min")
            .expect("srch-stop-min must exist in schema");
        assert_eq!(default_value(stop_min), json!(30));
        assert_eq!(stop_min.min_val, 1);
        assert_eq!(stop_min.max_val, 1440);

        let en = SettingsI18n::from_tag("en");
        assert_ne!(en.translate_zh(stop_on_exit.fallback_zh), stop_on_exit.fallback_zh);
        assert_ne!(en.translate_zh(stop_on_exit.desc_fallback_zh), stop_on_exit.desc_fallback_zh);
        assert_ne!(en.translate_zh(stop_min.desc_fallback_zh), stop_min.desc_fallback_zh);
    }

    #[test]
    fn general_update_mirror_schema_contract_and_i18n() {
        let def = find_setting_by_id("gen-update-mirror")
            .expect("gen-update-mirror must exist in schema");
        assert_eq!(def.page_id, "general");
        assert_eq!(def.tab_id, "");
        assert_eq!(def.level, SettingLevel::Standard);
        assert_eq!(def.kind, ControlKind::Toggle);
        assert_eq!(def.domain, "general");
        assert_eq!(def.field_path, "updateMirrorEnabled");
        assert_eq!(def.rpc_method, "general.updateSettings");
        assert_eq!(default_value(def), json!(true));

        let (method, payload) = build_domain_update_rpc(def, json!(false)).unwrap();
        assert_eq!(method, "general.updateSettings");
        assert_eq!(payload, json!({ "updateMirrorEnabled": false }));

        let en = SettingsI18n::from_tag("en");
        assert_eq!(
            en.translate_zh(def.fallback_zh),
            "Enable Official CDN Mirror for Updates"
        );
        assert_eq!(
            en.translate_zh(def.desc_fallback_zh),
            "Automatically select the fastest official regional mirror and GitHub Releases, always verified locally against official Ed25519 and SHA-256 signatures"
        );
        let ja = SettingsI18n::from_tag("ja");
        assert_ne!(ja.translate_zh(def.fallback_zh), def.fallback_zh);
        let ar = SettingsI18n::from_tag("ar");
        assert_ne!(ar.translate_zh(def.fallback_zh), def.fallback_zh);
    }

    #[test]
    fn all_schema_settings_have_bidirectional_cpp_rpc_wiring() {
        let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .expect("repo root");
        let clip_mgr_rs = std::fs::read_to_string(repo_root.join("crates/t3k-clipboard/src/manager.rs"))
            .expect("crates/t3k-clipboard/src/manager.rs");
        assert!(
            clip_mgr_rs.contains("\"clipboard.getSettings\""),
            "t3k-clipboard missing clipboard.getSettings RPC"
        );
        assert!(
            clip_mgr_rs.contains("\"clipboard.updateSettings\""),
            "t3k-clipboard missing clipboard.updateSettings RPC"
        );
        let patch_pos = clip_mgr_rs
            .find("fn apply_settings_patch(")
            .expect("apply_settings_patch");
        let patch_end = clip_mgr_rs[patch_pos..]
            .find("impl FeatureModule for ClipboardModule")
            .map(|o| patch_pos + o)
            .unwrap_or(clip_mgr_rs.len());
        let patch_blk = &clip_mgr_rs[patch_pos..patch_end];

        for def in SETTINGS_SCHEMA {
            if def.rpc_method == "clipboard.updateSettings" && !def.field_path.is_empty() {
                let needle = format!("\"{}\"", def.field_path);
                assert!(
                    patch_blk.contains(&needle),
                    "t3k-clipboard apply_settings_patch missing schema field {}",
                    def.field_path
                );
            }
            if let Some(dep) = def.depends_on
                && !dep.parent_id.is_empty() {
                    assert!(
                        find_setting_by_id(dep.parent_id).is_some(),
                        "Setting {} references missing parent_id {}",
                        def.id,
                        dep.parent_id
                    );
                }
        }
    }

    #[test]
    fn capture_pin_group_bar_mode_and_color_copy_auto_exit_schema_contracts() {
        let bar_mode = find_setting_by_id("cap-pin-group-bar-mode")
            .expect("cap-pin-group-bar-mode must exist");
        assert_eq!(bar_mode.page_id, "capture");
        assert_eq!(bar_mode.tab_id, "pin_region");
        assert_eq!(bar_mode.domain, "capture");
        assert_eq!(bar_mode.field_path, "pinGroupBarMode");
        assert_eq!(bar_mode.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(bar_mode), json!("off"));
        let vals: Vec<&str> = bar_mode.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["off", "auto_peek", "always"]);

        let color_exit = find_setting_by_id("cap-copy-color-exit")
            .expect("cap-copy-color-exit must exist");
        assert_eq!(color_exit.page_id, "capture");
        assert_eq!(color_exit.tab_id, "screenshot");
        assert_eq!(color_exit.domain, "capture");
        assert_eq!(color_exit.field_path, "copyColorAutoExit");
        assert_eq!(color_exit.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(color_exit), json!(true));
    }

    #[test]
    fn settings_alignment_p0_p1_p2_and_win_s_takeover_contracts() {
        // [P0-1] gen-tray-feature 依赖真实选项值 trigger_feature
        let tray_feat = find_setting_by_id("gen-tray-feature").expect("gen-tray-feature must exist");
        let mut domains = HashMap::new();
        assert_eq!(evaluate_dependency(&domains, tray_feat), DependencyEval::Hidden);
        domains.insert("general".into(), json!({ "trayLeftClickAction": "trigger_feature" }));
        assert_eq!(evaluate_dependency(&domains, tray_feat), DependencyEval::Met);

        // [P0-2] & [P0-3] 僵尸死开关与旧双轨 VLM 项已物理移除
        for dead in ["gen-min-tray", "gen-auto-rel-mem", "ocr-vlm-enable", "ocr-vlm-model"] {
            assert!(find_setting_by_id(dead).is_none(), "dead setting '{dead}' must be removed");
        }

        // [P1-1] WindowKit 开启子功能联动顶层 enabled: true（不再写入嵌套 settings.enabled）
        let snap_en = find_setting_by_id("wm-snap-en").expect("wm-snap-en must exist");
        let (m, p) = build_domain_update_rpc_with_context(&domains, snap_en, json!(true)).unwrap();
        assert_eq!(m, "windowManager.updateSettings");
        assert_eq!(p["enabled"], json!(true));
        assert!(p.pointer("/settings/enabled").is_none());
        assert_eq!(p.pointer("/settings/features/snapZones"), Some(&json!(true)));

        // [P1-4] ocr-win-lang 在 ppocr_v4 时隐藏，在 auto / windows 时可见
        let ocr_lang = find_setting_by_id("ocr-win-lang").expect("ocr-win-lang must exist");
        domains.insert("ocr".into(), json!({ "engine": "ppocr_v4" }));
        assert_eq!(evaluate_dependency(&domains, ocr_lang), DependencyEval::Hidden);
        domains.insert("ocr".into(), json!({ "engine": "windows" }));
        assert_eq!(evaluate_dependency(&domains, ocr_lang), DependencyEval::Met);

        // [P2-1] & [P2-2] 水印默认值、0.04 下限与演播室 6 项策略锁对齐
        let cap_opa = find_setting_by_id("stu-wm-opa").expect("stu-wm-opa must exist");
        assert!((default_value(cap_opa).as_f64().unwrap() - 0.14).abs() < 1e-6);
        assert_eq!(cap_opa.min_val, 4);

        let rec_text = find_setting_by_id("stu-wm-rec-text").expect("stu-wm-rec-text must exist");
        assert_eq!(default_value(rec_text), json!("{user} · {date} {time}"));

        let rec_opa = find_setting_by_id("stu-wm-rec-opa").expect("stu-wm-rec-opa must exist");
        assert_eq!(rec_opa.min_val, 4);

        domains.insert("recording".into(), json!({ "studioWatermarkPolicyForced": true }));
        for id in [
            "stu-wm-rec",
            "stu-wm-rec-mode",
            "stu-wm-rec-anchor",
            "stu-wm-rec-text",
            "stu-wm-rec-scale",
            "stu-wm-rec-opa",
        ] {
            let def = find_setting_by_id(id).expect("studio watermark def must exist");
            assert_eq!(def.locked_by_flag, Some("studioWatermarkPolicyForced"));
            assert!(is_setting_locked(&domains, def));
        }

        // [P2-3] 划词浮标进程黑名单默认值对齐后端 TranslationTypes.h
        let sel_bl = find_setting_by_id("tr-sel-blacklist").expect("tr-sel-blacklist must exist");
        assert_eq!(
            default_value(sel_bl),
            json!("Code.exe,devenv.exe,WindowsTerminal.exe,cmd.exe,powershell.exe,pwsh.exe")
        );

        // [#396] 搜索主热键提示 Win+S + 独立 takeoverWinS 开关契约
        let srch_hk = find_setting_by_id("srch-hk-main").expect("srch-hk-main must exist");
        assert!(srch_hk.desc_fallback_zh.contains("Win+S"));
        assert!(srch_hk.desc_fallback_en.contains("Win+S"));

        let takeover = find_setting_by_id("srch-takeover-wins").expect("srch-takeover-wins must exist");
        assert_eq!(takeover.page_id, "search");
        assert_eq!(takeover.tab_id, "general");
        assert_eq!(takeover.level, SettingLevel::Standard);
        assert_eq!(takeover.kind, ControlKind::Toggle);
        assert_eq!(takeover.domain, "search");
        assert_eq!(takeover.field_path, "takeoverWinS");
        assert_eq!(takeover.rpc_method, "search.saveSettings");
        assert_eq!(default_value(takeover), json!(false));
        let (tm, tp) = build_domain_update_rpc(takeover, json!(true)).unwrap();
        assert_eq!((tm.as_str(), tp), ("search.saveSettings", json!({ "takeoverWinS": true })));

        // [#400] 剪贴板回收站保留天数开关契约
        let trash_days = find_setting_by_id("clip-trash-days").expect("clip-trash-days must exist");
        assert_eq!(trash_days.page_id, "clipboard");
        assert_eq!(trash_days.tab_id, "privacy");
        assert_eq!(trash_days.domain, "clipboard");
        assert_eq!(trash_days.field_path, "trashRetentionDays");
        assert_eq!(trash_days.rpc_method, "clipboard.updateSettings");
        assert_eq!(default_value(trash_days), json!(7));
        assert_eq!((trash_days.min_val, trash_days.max_val), (0, 30));
        let (cm, cp) = build_domain_update_rpc(trash_days, json!(14)).unwrap();
        assert_eq!((cm.as_str(), cp), ("clipboard.updateSettings", json!({ "trashRetentionDays": 14 })));
    }

    #[test]
    fn ordered_visible_items_locks_schema_order_and_sticky_prevents_evaporation() {
        let i18n = SettingsI18n::from_tag("zh-CN");
        let mut domains = HashMap::new();

        // 1. 领域八支柱 1：展开「展开更多」后修改与重置任意 Advanced 项，ordered_visible_items 顺序 100% 锁定不动
        // 以 capture/pin_region 为例：同一 Section「贴图选字与交互」内含标准项与高级项 cap-pin-mid
        let expanded_filter = QueryFilter {
            page_id: "capture",
            sub_tab: "pin_region",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Standard,
            page_advanced_expanded: true,
            sticky_ids: None,
        };
        let before = query_settings(&domains, &i18n, &expanded_filter);
        let before_ids: Vec<&str> = before.ordered_visible_items.iter().map(|d| d.id).collect();
        assert!(before_ids.contains(&"cap-pin-mid"));
        assert!(before_ids.contains(&"cap-pin-tb-ann"));

        // 修改高级项 cap-pin-mid（原本在 advanced_items，修改后转入 primary_items）
        domains.insert("capture".into(), json!({ "pinMiddleClickAction": "close" }));
        let after_modify = query_settings(&domains, &i18n, &expanded_filter);
        let after_modify_ids: Vec<&str> = after_modify.ordered_visible_items.iter().map(|d| d.id).collect();
        assert_eq!(
            before_ids, after_modify_ids,
            "modifying an advanced item must NEVER reorder ordered_visible_items"
        );
        assert!(after_modify.primary_items.iter().any(|d| d.id == "cap-pin-mid"));

        // 2. 领域八支柱 2：会话级原地保活（Anti-Evaporation Sticky Pinning）
        // 2a. 在 Standard 未展开态下，已修改高级项 cap-pin-mid 浮现；用户点击重置回默认后，
        //     只要它在 sticky_ids 中，仍原地保留展示绝不从鼠标底下蒸发！
        let mut sticky: HashSet<&'static str> = HashSet::new();
        sticky.insert("cap-pin-mid");
        domains.insert("capture".into(), json!({ "pinMiddleClickAction": "reset_scale" }));
        let collapsed_sticky = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: Some(&sticky),
            },
        );
        assert!(collapsed_sticky.ordered_visible_items.iter().any(|d| d.id == "cap-pin-mid"));
        assert!(collapsed_sticky.primary_items.iter().any(|d| d.id == "cap-pin-mid"));

        // 清空 sticky_ids（如切页/切子页签）后恢复正常折叠
        let collapsed_clean = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert!(!collapsed_clean.ordered_visible_items.iter().any(|d| d.id == "cap-pin-mid"));

        // 2b. 在「仅看已修改」模式下重置某项回默认：sticky_ids 保活使其原地保留不蒸发
        let mod_only_sticky = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                search_query: "",
                modified_only: true,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: Some(&sticky),
            },
        );
        assert!(mod_only_sticky.ordered_visible_items.iter().any(|d| d.id == "cap-pin-mid"));
        let mod_only_clean = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                search_query: "",
                modified_only: true,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                sticky_ids: None,
            },
        );
        assert!(mod_only_clean.ordered_visible_items.is_empty());
    }

    #[test]
    fn folding_guard_stays_stable_when_modifying_one_of_three_advanced_items() {
        let i18n = SettingsI18n::from_tag("zh-CN");
        let mut domains = HashMap::new();

        // 寻找任一在 Standard 下静态待藏高级项数恰好为 3 或 4 的页面/子页签（如 general）
        // 验证修改其中 1~2 项使剩余未改高级项降到 <= 2 时，绝不触发 bypass_folding 导致其余项整批跳出！
        let gen_filter = QueryFilter {
            page_id: "general",
            sub_tab: "",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Standard,
            page_advanced_expanded: false,
            sticky_ids: None,
        };
        let base = query_settings(&domains, &i18n, &gen_filter);
        assert!(base.hidden_advanced_count >= 3, "general should fold >= 3 advanced items");

        // 取出所有被折叠的高级项 ID（展开一次查看），把除最后 2 项以外的高级项都改成非默认
        let expanded = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_advanced_expanded: true,
                ..gen_filter
            },
        );
        assert!(expanded.advanced_items.len() >= 3);
        let modify_count = expanded.advanced_items.len() - 2;
        for def in expanded.advanced_items.iter().take(modify_count) {
            let mut alt = match default_value(def) {
                Value::Bool(b) => json!(!b),
                Value::String(s) => {
                    if let Some(other) = def.choices.iter().find(|c| c.value != s) {
                        json!(other.value)
                    } else {
                        json!(format!("{s}_custom"))
                    }
                }
                Value::Number(n) => {
                    let cur = n.as_i64().unwrap_or(0);
                    json!(cur + 1)
                }
                _ => json!("modified"),
            };
            if def.kind == ControlKind::Choice {
                alt = normalize_setting_value(def, alt);
            }
            let dom = domains.entry(def.domain.to_string()).or_insert_with(|| json!({}));
            write_dotted_value(dom, def.field_path, alt);
        }

        // 此时剩余未改高级项刚好只剩 2 项；按新法则 4 静态计数仍 >= 3，
        // 绝不能因 3->2 临界翻转把最后 2 个未改高级项整批掀出来！
        let after = query_settings(&domains, &i18n, &gen_filter);
        assert_eq!(
            after.hidden_advanced_count, 2,
            "modifying advanced items down to 2 remaining must NOT trigger bypass_folding batch jitter"
        );
    }

    #[test]
    fn issue_417_413_and_shinelink_ocr_placement_schema_contracts() {
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");

        // 1. #417 贴图无边框：cap-pin-bstyle 升至 Standard 级且含 "none" 选项
        let bstyle = find_setting_by_id("cap-pin-bstyle").expect("cap-pin-bstyle must exist");
        assert_eq!(bstyle.level, SettingLevel::Standard);
        assert_eq!(bstyle.domain, "capture");
        assert_eq!(bstyle.field_path, "pinBorderStyle");
        assert!(
            bstyle.choices.iter().any(|c| c.value == "none" && c.fallback_zh == "无边框（纯图）" && c.fallback_en == "None (Borderless)"),
            "cap-pin-bstyle must include 'none' (borderless) choice"
        );
        let (bm, bp) = build_domain_update_rpc(bstyle, json!("none")).unwrap();
        assert_eq!((bm.as_str(), bp), ("capture.updateSettings", json!({ "pinBorderStyle": "none" })));

        let pin_border = find_setting_by_id("cap-pin-border").expect("cap-pin-border must exist");
        assert!(pin_border.desc_fallback_zh.contains("B 键"));
        assert!(bstyle.desc_fallback_zh.contains("B 键"));

        // 2. #413 双击贴图搜索增强：搜「双击关闭」「双击截图」「关闭截图」全部精准命中 cap-pin-dbl
        for query in ["双击关闭", "双击截图", "关闭截图", "shuangji guanbi", "close screenshot"] {
            let res = query_settings(
                &domains,
                &i18n,
                &QueryFilter {
                    search_query: query,
                    ..Default::default()
                },
            );
            assert!(
                res.ordered_visible_items.iter().any(|d| d.id == "cap-pin-dbl"),
                "query '{query}' must hit cap-pin-dbl"
            );
        }
        let pin_mid = find_setting_by_id("cap-pin-mid").expect("cap-pin-mid must exist");
        assert!(pin_mid.keywords.contains("zhongjian"));
        assert!(pin_mid.keywords.contains("guanbi"));

        // 3. @ShineLinQ OCR/翻译结果窗弹出位置策略设置项 + 尺寸记忆描述对齐
        let placement = find_setting_by_id("ocr-result-placement-mode")
            .expect("ocr-result-placement-mode must exist");
        assert_eq!(placement.page_id, "ocr");
        assert_eq!(placement.tab_id, "recognize");
        assert_eq!(placement.level, SettingLevel::Standard);
        assert_eq!(placement.kind, ControlKind::Choice);
        assert_eq!(placement.domain, "ocr");
        assert_eq!(placement.field_path, "resultWindowPlacementMode");
        assert_eq!(placement.rpc_method, "ocr.updateSettings");
        assert_eq!(default_value(placement), json!("remember"));
        let pvals: Vec<&str> = placement.choices.iter().map(|c| c.value).collect();
        assert_eq!(pvals, vec!["remember", "center", "near_anchor"]);
        let (pm, pp) = build_domain_update_rpc(placement, json!("center")).unwrap();
        assert_eq!((pm.as_str(), pp), ("ocr.updateSettings", json!({ "resultWindowPlacementMode": "center" })));

        let rem_size = find_setting_by_id("ocr-remember-window-size")
            .expect("ocr-remember-window-size must exist");
        assert!(rem_size.desc_fallback_zh.contains("居中"));
        assert!(rem_size.desc_fallback_en.to_ascii_lowercase().contains("center"));
    }

    #[test]
    fn cap_element_detect_granularity_schema_contract() {
        let def = find_setting_by_id("cap-detect-granularity")
            .expect("cap-detect-granularity must exist");
        assert_eq!(def.page_id, "capture");
        assert_eq!(def.tab_id, "screenshot");
        assert_eq!(def.level, SettingLevel::Standard);
        assert_eq!(def.kind, ControlKind::Choice);
        assert_eq!(def.domain, "capture");
        assert_eq!(def.field_path, "elementDetectGranularity");
        assert_eq!(def.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(def), json!("standard"));

        let vals: Vec<&str> = def.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["standard", "fine"]);

        let (m, p) = build_domain_update_rpc(def, json!("fine")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("capture.updateSettings", json!({ "elementDetectGranularity": "fine" }))
        );

        let mut domains = HashMap::new();
        domains.insert("capture".into(), json!({ "autoDetectWindow": false }));
        assert_eq!(evaluate_dependency(&domains, def), DependencyEval::Hidden);
        domains.insert("capture".into(), json!({ "autoDetectWindow": true }));
        assert_eq!(evaluate_dependency(&domains, def), DependencyEval::Met);
    }

    #[test]
    fn issue_473_pin_toolbar_trigger_and_issue_474_gen_admin_ime_hint_schema_contracts() {
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");

        // 1. #473 贴图工具栏显示时机 3 档分段开关契约
        let trigger = find_setting_by_id("cap-pin-toolbar-trigger")
            .expect("cap-pin-toolbar-trigger must exist");
        assert_eq!(trigger.page_id, "capture");
        assert_eq!(trigger.tab_id, "pin_region");
        assert_eq!(trigger.level, SettingLevel::Standard);
        assert_eq!(trigger.kind, ControlKind::Choice);
        assert_eq!(trigger.domain, "capture");
        assert_eq!(trigger.field_path, "pinToolbarTriggerMode");
        assert_eq!(trigger.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(trigger), json!("hover"));
        let vals: Vec<&str> = trigger.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["hover", "click", "never"]);
        assert_eq!(trigger.choices[0].fallback_zh, "悬停显示");
        assert_eq!(trigger.choices[0].fallback_en, "On Hover");
        assert_eq!(trigger.choices[1].fallback_zh, "单击显隐");
        assert_eq!(trigger.choices[1].fallback_en, "Click to Toggle");
        assert_eq!(trigger.choices[2].fallback_zh, "始终隐藏");
        assert_eq!(trigger.choices[2].fallback_en, "Always Hidden");
        let (tm, tp) = build_domain_update_rpc(trigger, json!("click")).unwrap();
        assert_eq!(
            (tm.as_str(), tp),
            ("capture.updateSettings", json!({ "pinToolbarTriggerMode": "click" }))
        );

        // 确认紧邻 cap-pin-dbl 出现在 pin_region -> 贴图选字与交互分组
        let pin_res = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                ..Default::default()
            },
        );
        let ids: Vec<&str> = pin_res.ordered_visible_items.iter().map(|d| d.id).collect();
        let dbl_idx = ids
            .iter()
            .position(|&id| id == "cap-pin-dbl")
            .expect("cap-pin-dbl visible");
        let trig_idx = ids
            .iter()
            .position(|&id| id == "cap-pin-toolbar-trigger")
            .expect("cap-pin-toolbar-trigger visible");
        assert_eq!(
            trig_idx,
            dbl_idx + 1,
            "cap-pin-toolbar-trigger must sit right after cap-pin-dbl"
        );

        // 2. #474 常规设置 gen-admin 提权与第三方输入法权限隔离提示
        let gen_admin = find_setting_by_id("gen-admin").expect("gen-admin must exist");
        assert!(gen_admin.desc_fallback_zh.contains("输入法"));
        assert!(gen_admin.desc_fallback_en.contains("IME"));
    }

    #[test]
    fn issue_471_pin_fold_thumbnail_mode_and_hover_peek_schema_contract() {
        let mode_def = find_setting_by_id("cap-pin-fold-mode")
            .expect("cap-pin-fold-mode must exist");
        assert_eq!(mode_def.page_id, "capture");
        assert_eq!(mode_def.tab_id, "pin_region");
        assert_eq!(mode_def.level, SettingLevel::Standard);
        assert_eq!(mode_def.kind, ControlKind::Choice);
        assert_eq!(mode_def.domain, "capture");
        assert_eq!(mode_def.field_path, "pinFoldThumbnailMode");
        assert_eq!(mode_def.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(mode_def), json!("smart"));
        let vals: Vec<&str> = mode_def.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["smart", "full", "corner"]);
        let (mm, mp) = build_domain_update_rpc(mode_def, json!("corner")).unwrap();
        assert_eq!((mm.as_str(), mp), ("capture.updateSettings", json!({ "pinFoldThumbnailMode": "corner" })));

        let peek_def = find_setting_by_id("cap-pin-fold-hover-peek")
            .expect("cap-pin-fold-hover-peek must exist");
        assert_eq!(peek_def.page_id, "capture");
        assert_eq!(peek_def.tab_id, "pin_region");
        assert_eq!(peek_def.level, SettingLevel::Standard);
        assert_eq!(peek_def.kind, ControlKind::Toggle);
        assert_eq!(peek_def.domain, "capture");
        assert_eq!(peek_def.field_path, "pinFoldHoverPeek");
        assert_eq!(peek_def.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(peek_def), json!(true));
        let (pm, pp) = build_domain_update_rpc(peek_def, json!(false)).unwrap();
        assert_eq!((pm.as_str(), pp), ("capture.updateSettings", json!({ "pinFoldHoverPeek": false })));

        // 校验两项紧邻位于 cap-pin-toolbar-trigger 正下方（capture / pin_region）
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");
        let res = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                view_mode: SettingsViewMode::Standard,
                ..Default::default()
            },
        );
        let ids: Vec<&str> = res.ordered_visible_items.iter().map(|d| d.id).collect();
        let trig_idx = ids
            .iter()
            .position(|&id| id == "cap-pin-toolbar-trigger")
            .expect("cap-pin-toolbar-trigger visible");
        assert_eq!(ids.get(trig_idx + 1), Some(&"cap-pin-fold-mode"));
        assert_eq!(ids.get(trig_idx + 2), Some(&"cap-pin-fold-hover-peek"));

        // 校验全部 16 语种词典键值非空且不回退英文到中文
        for &(code, _, _) in crate::i18n::SUPPORTED_LANGUAGES {
            let loc = SettingsI18n::from_tag(code);
            assert!(!loc.t(mode_def.label_key, "").is_empty(), "missing mode title in {code}");
            assert!(!loc.t(mode_def.desc_key, "").is_empty(), "missing mode desc in {code}");
            assert!(!loc.t(peek_def.label_key, "").is_empty(), "missing peek title in {code}");
            assert!(!loc.t(peek_def.desc_key, "").is_empty(), "missing peek desc in {code}");
            for ch in mode_def.choices {
                assert!(!loc.t(ch.label_key, "").is_empty(), "missing choice {} in {code}", ch.value);
            }
        }
    }

    #[test]
    fn v1_7_19_pin_autofit_and_per_module_context_menu_schema_contracts() {
        // 1. 严禁在「常规设置」新增任何资源管理器右键菜单开关
        for def in SETTINGS_SCHEMA.iter().filter(|d| d.page_id == "general") {
            assert!(
                !def.field_path.to_ascii_lowercase().contains("contextmenu")
                    && !def.id.contains("-ctx-"),
                "general page must never contain context menu setting '{}'",
                def.id
            );
        }

        // 2. 贴图超大原图自动适配屏幕（默认 true，紧邻 cap-pin-fold-hover-peek）
        let autofit = find_setting_by_id("cap-pin-autofit")
            .expect("cap-pin-autofit must exist");
        assert_eq!(autofit.page_id, "capture");
        assert_eq!(autofit.tab_id, "pin_region");
        assert_eq!(autofit.level, SettingLevel::Standard);
        assert_eq!(autofit.kind, ControlKind::Toggle);
        assert_eq!(autofit.domain, "capture");
        assert_eq!(autofit.field_path, "pinAutoFitOversized");
        assert_eq!(autofit.rpc_method, "capture.updateSettings");
        assert_eq!(autofit.label_key, "capture.pinAutoFitOversizedTitle");
        assert_eq!(autofit.desc_key, "capture.pinAutoFitOversizedDesc");
        assert_eq!(default_value(autofit), json!(true));
        let (am, ap) = build_domain_update_rpc(autofit, json!(false)).unwrap();
        assert_eq!((am.as_str(), ap), ("capture.updateSettings", json!({ "pinAutoFitOversized": false })));

        let domains = HashMap::new();
        let zh_i18n = SettingsI18n::from_tag("zh-CN");
        let pin_res = query_settings(
            &domains,
            &zh_i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "pin_region",
                view_mode: SettingsViewMode::Standard,
                ..Default::default()
            },
        );
        let pin_ids: Vec<&str> = pin_res.ordered_visible_items.iter().map(|d| d.id).collect();
        let peek_idx = pin_ids
            .iter()
            .position(|&id| id == "cap-pin-fold-hover-peek")
            .expect("cap-pin-fold-hover-peek visible");
        assert_eq!(pin_ids.get(peek_idx + 1), Some(&"cap-pin-autofit"));

        // 3. 四大模块独立右键菜单开关（全部默认 false，归属各自模块页）
        let ctx_specs = [
            (
                "ocr-ctx-image",
                "ocr",
                "recognize",
                "ocr",
                "contextMenuOcrImage",
                "ocr.updateSettings",
                "ocr.contextMenuOcrImageTitle",
                "ocr.contextMenuOcrImageDesc",
            ),
            (
                "srch-ctx-folder",
                "search",
                "general",
                "search",
                "contextMenuFolderSearch",
                "search.saveSettings",
                "search.contextMenuFolderSearchTitle",
                "search.contextMenuFolderSearchDesc",
            ),
            (
                "pic-ctx-open",
                "picasa_viewer",
                "",
                "picasa",
                "contextMenuOpenImage",
                "picasaViewer.updateSettings",
                "picasa.contextMenuOpenImageTitle",
                "picasa.contextMenuOpenImageDesc",
            ),
            (
                "dlg-ctx-fav",
                "dialog_enhancer",
                "behavior",
                "dialog",
                "contextMenuAddFavorite",
                "dialog.updateConfig",
                "dialog.contextMenuAddFavoriteTitle",
                "dialog.contextMenuAddFavoriteDesc",
            ),
        ];

        for (id, page, tab, dom, fp, rpc, lkey, dkey) in ctx_specs {
            let def = find_setting_by_id(id).unwrap_or_else(|| panic!("{id} must exist"));
            assert_eq!(def.page_id, page);
            assert_eq!(def.tab_id, tab);
            assert_eq!(def.level, SettingLevel::Standard);
            assert_eq!(def.kind, ControlKind::Toggle);
            assert_eq!(def.domain, dom);
            assert_eq!(def.field_path, fp);
            assert_eq!(def.rpc_method, rpc);
            assert_eq!(def.label_key, lkey);
            assert_eq!(def.desc_key, dkey);
            assert_eq!(default_value(def), json!(false), "{id} must default to false");
            let (m, p) = build_domain_update_rpc(def, json!(true)).unwrap();
            assert_eq!(m, rpc);
            assert_eq!(p, json!({ fp: true }));
        }

        // 4. 校验 srch-ctx-folder 紧邻 srch-auto-scope
        let srch_res = query_settings(
            &domains,
            &zh_i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "general",
                view_mode: SettingsViewMode::Standard,
                ..Default::default()
            },
        );
        let srch_ids: Vec<&str> = srch_res.ordered_visible_items.iter().map(|d| d.id).collect();
        let auto_scope_idx = srch_ids
            .iter()
            .position(|&id| id == "srch-auto-scope")
            .expect("srch-auto-scope visible");
        assert_eq!(srch_ids.get(auto_scope_idx + 1), Some(&"srch-ctx-folder"));

        // 5. 校验已有 cap-ctx-pin 保持默认 false 且位于 capture / pin_region
        let cap_ctx_pin = find_setting_by_id("cap-ctx-pin").expect("cap-ctx-pin must exist");
        assert_eq!((cap_ctx_pin.page_id, cap_ctx_pin.tab_id), ("capture", "pin_region"));
        assert_eq!(default_value(cap_ctx_pin), json!(false));

        // 6. 校验全部 16 语种词典完整覆盖 5 个新设置项与 QuickLook 新增 tr_zh 词条
        let all_new_defs = [
            autofit,
            find_setting_by_id("ocr-ctx-image").unwrap(),
            find_setting_by_id("srch-ctx-folder").unwrap(),
            find_setting_by_id("pic-ctx-open").unwrap(),
            find_setting_by_id("dlg-ctx-fav").unwrap(),
        ];
        for &(code, _, _) in crate::i18n::SUPPORTED_LANGUAGES {
            let loc = SettingsI18n::from_tag(code);
            for def in all_new_defs {
                let lbl = loc.t(def.label_key, "");
                let desc = loc.t(def.desc_key, "");
                assert!(!lbl.is_empty(), "missing {} in {code}", def.label_key);
                assert!(!desc.is_empty(), "missing {} in {code}", def.desc_key);
                if code != "zh" && code != "zh-TW" {
                    assert_ne!(lbl, def.fallback_zh, "{} fell back to zh in {code}", def.label_key);
                    assert_ne!(desc, def.desc_fallback_zh, "{} fell back to zh in {code}", def.desc_key);
                }
            }
            for zh_phrase in [
                "文件选择对话框",
                "资源管理器右键菜单",
                "场景适配与右键预览：",
                "QuickLook 模块已停用，以下场景适配与右键预览入口暂不生效；请先启用模块。",
                "在资源管理器、文件选择对话框与第三方文件管理器中按空格瞬间预览文档、代码与图像",
            ] {
                let translated = loc.translate_zh(zh_phrase);
                assert!(!translated.is_empty(), "empty translation for '{zh_phrase}' in {code}");
                if code != "zh" {
                    assert_ne!(translated, zh_phrase, "'{zh_phrase}' fell back to zh in {code}");
                }
            }
        }
    }

    #[test]
    fn v1_7_19_terminology_ssot_and_legacy_alias_search_contracts() {
        // 1. 核验全部 9 组核心模块与系统页在 PAGES 与 zh/en 词典中 100% 一致
        let expected_pages = [
            ("keyboard_remapper", "键鼠映射", "Key & Mouse Remap"),
            ("text_expander", "快捷短语", "Text Expander"),
            ("clipboard", "历史剪贴板", "Clipboard History"),
            ("search", "全局搜索", "Instant Search"),
            ("spotlight", "聚光灯与鼠标特效", "Spotlight & Mouse FX"),
            ("picasa_viewer", "Picasa 看图器", "Picasa Viewer"),
            ("remote_boost", "远程控制增强", "Remote Boost"),
            ("dialog_enhancer", "对话框助手", "Dialog Enhancer"),
            ("hotcorner", "触发角与贴边", "Hot Corners & Edges"),
            ("general", "常规设置", "General"),
            ("stats", "按键统计", "Key Statistics"),
            ("performance", "性能与内存", "Performance & Memory"),
            ("about", "关于与更新", "About & Updates"),
        ];
        let zh_loc = SettingsI18n::from_tag("zh-CN");
        let en_loc = SettingsI18n::from_tag("en-US");
        for (pid, exp_zh, exp_en) in expected_pages {
            let page = find_page_by_id(pid).unwrap_or_else(|| panic!("missing page {pid}"));
            assert_eq!(page.fallback_zh, exp_zh, "PAGES[{pid}].fallback_zh mismatch");
            assert_eq!(page.fallback_en, exp_en, "PAGES[{pid}].fallback_en mismatch");
            assert_eq!(
                zh_loc.t_or_bilingual(page.label_key, page.fallback_zh, page.fallback_en),
                exp_zh,
                "zh nav label mismatch for {pid}"
            );
            assert_eq!(
                en_loc.t_or_bilingual(page.label_key, page.fallback_zh, page.fallback_en),
                exp_en,
                "en nav label mismatch for {pid}"
            );
        }

        // 2. 键鼠映射副标题明确覆盖键盘+鼠标/侧键+CapsLock 超键层+多步宏；内部子页签「键盘映射」保留独立翻译
        let kr_page = find_page_by_id("keyboard_remapper").unwrap();
        assert!(kr_page.sub_fallback_zh.contains("鼠标"));
        assert!(kr_page.sub_fallback_zh.contains("多步宏"));
        assert!(kr_page.sub_fallback_en.to_ascii_lowercase().contains("mouse"));
        assert_eq!(zh_loc.t("keyboardRemapper.keyboardTabLabel", ""), "键盘映射");
        assert_eq!(en_loc.t("keyboardRemapper.keyboardTabLabel", ""), "Keyboard Remap");

        // 3. 屏幕贴图术语清零「贴到桌面」与「Pin to Desktop」
        for sid in ["cap-hk-quick-pin", "cap-sc-pin", "cap-ctx-pin"] {
            let def = find_setting_by_id(sid).unwrap();
            assert!(!def.fallback_zh.contains("贴到桌面"), "{sid} title leaked 贴到桌面");
            assert!(!def.desc_fallback_zh.contains("贴到桌面"), "{sid} desc leaked 贴到桌面");
            assert!(
                !def.fallback_en.to_ascii_lowercase().contains("desktop"),
                "{sid} en title leaked desktop"
            );
        }
        let after_sel = find_setting_by_id("cap-after-select").unwrap();
        let pin_choice = after_sel.choices.iter().find(|c| c.value == "pin").unwrap();
        assert_eq!(pin_choice.fallback_zh, "立即屏幕贴图");
        assert_eq!(pin_choice.fallback_en, "Pin to Screen Immediately");

        for &(code, _, _) in crate::i18n::SUPPORTED_LANGUAGES {
            let loc = SettingsI18n::from_tag(code);
            for key in [
                "clipboard.actionPinToScreen",
                "search.menuPin",
                "quicklook.pinImageTitle",
                "gpui.media_0001",
                "gpui.search_0394",
                "gpui.search_0412",
            ] {
                let val = loc.t(key, "");
                assert!(!val.is_empty(), "empty {key} in {code}");
                assert!(
                    !val.contains("贴到桌面") && !val.contains("贴图到桌面") && !val.contains("貼圖到桌面"),
                    "{key} in {code} leaked legacy 贴到桌面: {val}"
                );
                if code == "en" {
                    assert!(
                        !val.to_ascii_lowercase().contains("desktop"),
                        "{key} in en leaked desktop: {val}"
                    );
                }
            }
        }

        // 4. Ctrl+K 旧称别名检索 100% 兼容
        let domains = HashMap::new();
        for (alias, expected_page_id) in [
            ("文本扩展器", "text_expander"),
            ("文件搜索", "search"),
            ("全局快速搜索", "search"),
            ("剪贴板历史", "clipboard"),
            ("文件对话框助手", "dialog_enhancer"),
            ("鼠标演示与特效", "spotlight"),
            ("远程协助增强", "remote_boost"),
            ("Picasa 图片查看器", "picasa_viewer"),
            ("贴到桌面", "capture"),
        ] {
            let res = query_settings(
                &domains,
                &zh_loc,
                &QueryFilter {
                    search_query: alias,
                    ..Default::default()
                },
            );
            assert!(
                res.ordered_visible_items.iter().any(|d| d.page_id == expected_page_id),
                "legacy alias '{alias}' must still match settings on page '{expected_page_id}'"
            );
        }
        assert!(page_search_aliases("keyboard_remapper").contains("键盘映射"));
        assert!(page_search_aliases("keyboard_remapper").contains("keyboard remapper"));
    }

    #[test]
    fn issue_472_clipboard_hide_on_pin_schema_contract() {
        let def = find_setting_by_id("clip-hide-pin").expect("clip-hide-pin must exist");
        assert_eq!(def.page_id, "clipboard");
        assert_eq!(def.tab_id, "behavior");
        assert_eq!(def.level, SettingLevel::Standard);
        assert_eq!(def.kind, ControlKind::Toggle);
        assert_eq!(def.domain, "clipboard");
        assert_eq!(def.field_path, "hideOnPin");
        assert_eq!(def.rpc_method, "clipboard.updateSettings");
        assert_eq!(default_value(def), json!(true));
        assert_eq!(def.fallback_zh, "贴图到屏幕后自动关闭面板");
        assert_eq!(def.fallback_en, "Hide After Pin to Screen");
        assert_eq!(def.desc_fallback_zh, "关闭后可连续把多条历史图片或文本贴到屏幕对照");
        assert_eq!(
            def.desc_fallback_en,
            "Keep clipboard open while pinning multiple items to screen"
        );
        let (method, payload) = build_domain_update_rpc(def, json!(false)).unwrap();
        assert_eq!(
            (method.as_str(), payload),
            ("clipboard.updateSettings", json!({ "hideOnPin": false }))
        );

        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");
        let res = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "clipboard",
                sub_tab: "behavior",
                view_mode: SettingsViewMode::Standard,
                ..Default::default()
            },
        );
        let ids: Vec<&str> = res.ordered_visible_items.iter().map(|d| d.id).collect();
        let paste_idx = ids
            .iter()
            .position(|&id| id == "clip-hide-paste")
            .expect("clip-hide-paste visible");
        assert_eq!(
            ids.get(paste_idx + 1),
            Some(&"clip-hide-pin"),
            "clip-hide-pin must sit directly below clip-hide-paste"
        );
    }

    #[test]
    fn performance_page_visibility_and_default_view_mode_contracts() {
        assert_eq!(SettingsViewMode::default(), SettingsViewMode::Standard);
        assert_eq!(SettingsViewMode::from_str(""), SettingsViewMode::Standard);

        let perf_page = find_page_by_id("performance").expect("performance page must exist");
        let gen_page = find_page_by_id("general").expect("general page must exist");
        let cap_page = find_page_by_id("capture").expect("capture page must exist");

        let mut active_set = HashSet::new();
        active_set.insert("capture".to_string());
        let active_slice = vec!["capture".to_string()];

        // 兼容 &HashSet<String> 与 &[String] 两种调用形态
        assert!(!is_page_visible_in_sidebar_for_mode(perf_page, &active_set, SettingsViewMode::Simple));
        assert!(!is_page_visible_in_sidebar_for_mode(perf_page, &active_set, SettingsViewMode::Standard));
        assert!(is_page_visible_in_sidebar_for_mode(perf_page, &active_set, SettingsViewMode::Advanced));
        assert!(!is_page_visible_in_sidebar_for_mode(perf_page, active_slice.as_slice(), SettingsViewMode::Simple));
        assert!(!is_page_visible_in_sidebar_for_mode(perf_page, active_slice.as_slice(), SettingsViewMode::Standard));
        assert!(is_page_visible_in_sidebar_for_mode(perf_page, active_slice.as_slice(), SettingsViewMode::Advanced));

        // 常规页与已启用工具页在三档模式下均可见，未启用工具页始终隐藏
        for vm in [SettingsViewMode::Simple, SettingsViewMode::Standard, SettingsViewMode::Advanced] {
            assert!(is_page_visible_in_sidebar_for_mode(gen_page, &active_set, vm));
            assert!(is_page_visible_in_sidebar_for_mode(cap_page, active_slice.as_slice(), vm));
            assert!(!is_page_visible_in_sidebar_for_mode(
                find_page_by_id("todo").unwrap(),
                active_slice.as_slice(),
                vm,
            ));
        }

        // 旧签名向后兼容
        assert!(is_page_visible_in_sidebar(perf_page, &active_set));
    }

    #[test]
    fn spotlight_three_sub_tabs_cover_all_spotlight_settings() {
        let tabs: Vec<&str> = PAGE_TABS
            .iter()
            .filter(|t| t.page_id == "spotlight")
            .map(|t| t.id)
            .collect();
        assert_eq!(tabs, vec!["focus", "annotator", "mouse_fx"]);
        assert_eq!(default_sub_tab("spotlight"), "focus");

        let spot_defs: Vec<&SettingDef> = SETTINGS_SCHEMA
            .iter()
            .filter(|d| d.page_id == "spotlight")
            .collect();
        assert_eq!(spot_defs.len(), 18);
        for def in &spot_defs {
            assert!(
                tabs.contains(&def.tab_id),
                "spotlight setting '{}' has invalid tab_id '{}'",
                def.id,
                def.tab_id
            );
        }
        assert_eq!(find_setting_by_id("spot-hk-trigger").unwrap().tab_id, "focus");
        assert_eq!(find_setting_by_id("spot-zoom-lvl").unwrap().tab_id, "focus");
        assert_eq!(find_setting_by_id("spot-hk-annotator").unwrap().tab_id, "annotator");
        assert_eq!(find_setting_by_id("spot-annotator-hl-opacity").unwrap().tab_id, "annotator");
        assert_eq!(find_setting_by_id("spot-l-col").unwrap().tab_id, "mouse_fx");
        assert_eq!(find_setting_by_id("spot-trail-cmode").unwrap().tab_id, "mouse_fx");
    }

    #[test]
    fn schema_jargon_cleanup_dedup_and_level_calibration_contracts() {
        // 1. 资源管理器直接打字搜单一事实源
        assert!(find_setting_by_id("dlg-type-exp").is_none());
        assert!(find_setting_by_id("dlg-type-dlg").is_some());
        assert!(find_setting_by_id("srch-explorer-type").is_some());

        // 2. 清理工程黑话与泄露枚举数字 / dp 单位 / s2t 编码
        for def in SETTINGS_SCHEMA {
            assert!(!def.fallback_zh.contains("CF_HDROP"), "{} leaked CF_HDROP", def.id);
            assert!(!def.fallback_en.contains("CF_HDROP"), "{} leaked CF_HDROP", def.id);
            assert!(!def.desc_fallback_zh.contains("(0)"), "{} leaked enum (0)", def.id);
            assert!(!def.desc_fallback_zh.contains("(1)"), "{} leaked enum (1)", def.id);
            assert!(!def.desc_fallback_zh.contains("(2)"), "{} leaked enum (2)", def.id);
            assert_ne!(def.unit, "dp", "{} still uses dp unit instead of px", def.id);
            for opt in def.choices {
                for forbidden in ["s2t", "t2s", "s2twp", "tw2sp", "s2hk", "hk2s"] {
                    assert!(
                        !opt.fallback_zh.contains(forbidden) && !opt.fallback_en.contains(forbidden),
                        "{} choice '{}' leaked '{}'",
                        def.id,
                        opt.value,
                        forbidden
                    );
                }
            }
        }

        // 3. 核验细碎微调项均合理收归 Advanced 级
        for adv_id in [
            "clip-hide-pin-other",
            "clip-keep-drag",
            "clip-single-click",
            "clip-minimal",
            "wm-qs-borders",
            "wm-qs-lgicons",
            "ocr-compute-backend",
            "ocr-worker-idle",
            "cap-overlay-renderer",
        ] {
            let def = find_setting_by_id(adv_id).unwrap_or_else(|| panic!("missing {adv_id}"));
            assert_eq!(def.level, SettingLevel::Advanced, "{adv_id} must be Advanced");
        }
    }

    #[test]
    fn issue_501_cap_overlay_renderer_advanced_schema_contract() {
        let def = find_setting_by_id("cap-overlay-renderer")
            .expect("cap-overlay-renderer must exist");
        assert_eq!(def.page_id, "capture");
        assert_eq!(def.tab_id, "screenshot");
        assert_eq!(def.level, SettingLevel::Advanced);
        assert_eq!(def.kind, ControlKind::Choice);
        assert_eq!(def.domain, "capture");
        assert_eq!(def.field_path, "overlayRenderer");
        assert_eq!(def.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(def), json!("auto"));
        assert!(!def.label_key.is_empty());
        assert!(!def.desc_key.is_empty());

        let vals: Vec<&str> = def.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["auto", "dcomp", "software"]);
        for opt in def.choices {
            assert!(!opt.label_key.is_empty(), "choice {} must bind i18n key", opt.value);
        }

        let (m, p) = build_domain_update_rpc(def, json!("software")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("capture.updateSettings", json!({ "overlayRenderer": "software" }))
        );

        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");

        // 简洁模式下被折叠（capture/screenshot 待藏项远超最小折叠阈值 2），展开后落入 advanced_items
        let simple_collapsed = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "screenshot",
                view_mode: SettingsViewMode::Simple,
                page_advanced_expanded: false,
                ..Default::default()
            },
        );
        assert!(
            !simple_collapsed.ordered_visible_items.iter().any(|d| d.id == "cap-overlay-renderer"),
            "cap-overlay-renderer must stay hidden in Simple mode when collapsed"
        );
        assert!(simple_collapsed.hidden_advanced_count >= 3);

        let simple_expanded = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "screenshot",
                view_mode: SettingsViewMode::Simple,
                page_advanced_expanded: true,
                ..Default::default()
            },
        );
        assert!(
            simple_expanded.advanced_items.iter().any(|d| d.id == "cap-overlay-renderer"),
            "cap-overlay-renderer must appear in advanced_items when expanded"
        );

        // 简洁模式下改为非默认值（software）时应自动浮现，避免黑箱生效
        let mut modified_domains = HashMap::new();
        modified_domains.insert("capture".to_string(), json!({ "overlayRenderer": "software" }));
        let simple_modified = query_settings(
            &modified_domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "screenshot",
                view_mode: SettingsViewMode::Simple,
                page_advanced_expanded: false,
                ..Default::default()
            },
        );
        assert!(
            simple_modified.primary_items.iter().any(|d| d.id == "cap-overlay-renderer"),
            "modified cap-overlay-renderer must surface in Simple mode"
        );

        // 高级模式直显，且全局搜索命中中英文与技术关键词
        let adv_res = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "capture",
                sub_tab: "screenshot",
                view_mode: SettingsViewMode::Advanced,
                ..Default::default()
            },
        );
        assert!(
            adv_res.ordered_visible_items.iter().any(|d| d.id == "cap-overlay-renderer"),
            "cap-overlay-renderer must be visible in Advanced mode"
        );
        for q in ["黑屏", "DirectComposition", "overlayRenderer", "软件"] {
            let hit = query_settings(
                &domains,
                &i18n,
                &QueryFilter {
                    search_query: q,
                    ..Default::default()
                },
            );
            assert!(
                hit.ordered_visible_items.iter().any(|d| d.id == "cap-overlay-renderer"),
                "global search '{q}' must find cap-overlay-renderer"
            );
        }

        // 16 语种多语言词典契约核验（无空串、非中文无汉字泄漏）
        for lang in ["zh", "zh-TW", "en", "ja", "ko", "de", "fr", "ar", "ru"] {
            let loc = SettingsI18n::from_tag(lang);
            let title = loc.t_or_bilingual(def.label_key, def.fallback_zh, def.fallback_en);
            let desc = loc.t_or_bilingual(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en);
            assert!(!title.is_empty(), "empty title for {lang}");
            assert!(!desc.is_empty(), "empty desc for {lang}");
            for opt in def.choices {
                let lbl = loc.t_or_bilingual(opt.label_key, opt.fallback_zh, opt.fallback_en);
                assert!(!lbl.is_empty(), "empty choice {} for {lang}", opt.value);
            }
            if lang != "zh" && lang != "zh-TW" {
                assert_ne!(title, def.fallback_zh, "non-Chinese locale {lang} leaked zh title");
            }
        }
    }

    #[test]
    fn issue_518_521_clipboard_placement_modes_and_standard_size_schema_contract() {
        let pos_mode = find_setting_by_id("clip-pos-mode").expect("clip-pos-mode must exist");
        let win_w = find_setting_by_id("clip-win-w").expect("clip-win-w must exist");
        let win_h = find_setting_by_id("clip-win-h").expect("clip-win-h must exist");
        let lock_bounds = find_setting_by_id("clip-lock-bounds").expect("clip-lock-bounds must exist");
        let fixed_x = find_setting_by_id("clip-fixed-x").expect("clip-fixed-x must exist");
        let fixed_y = find_setting_by_id("clip-fixed-y").expect("clip-fixed-y must exist");

        // #521: 4 种显式定位模式（follow_mouse / center / remember_last / fixed）
        let mode_vals: Vec<&str> = pos_mode.choices.iter().map(|c| c.value).collect();
        assert_eq!(mode_vals, vec!["follow_mouse", "center", "remember_last", "fixed"]);
        assert_eq!(pos_mode.level, SettingLevel::Standard);

        // #518: 弹窗宽高提升至 Standard 默认直显，不再藏于高级折叠区
        assert_eq!(win_w.level, SettingLevel::Standard);
        assert_eq!(win_h.level, SettingLevel::Standard);
        assert_eq!(lock_bounds.level, SettingLevel::Standard);

        let domains = HashMap::new();
        let zh_i18n = SettingsI18n::from_tag("zh-CN");
        let std_out = query_settings(
            &domains,
            &zh_i18n,
            &QueryFilter {
                page_id: "clipboard",
                sub_tab: "behavior",
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
                ..Default::default()
            },
        );
        for id in ["clip-pos-mode", "clip-win-w", "clip-win-h", "clip-lock-bounds"] {
            assert!(
                std_out.primary_items.iter().any(|d| d.id == id),
                "{id} must be directly visible in Standard view"
            );
        }

        // #521: 在设置页编辑 fixedX / fixedY 自动附带 hasFixedAnchor: true
        let (mx, px) = build_domain_update_rpc_with_context(&domains, fixed_x, json!(180)).unwrap();
        assert_eq!((mx.as_str(), px), ("clipboard.updateSettings", json!({"hasFixedAnchor": true, "fixedX": 180})));
        let (my, py) = build_domain_update_rpc_with_context(&domains, fixed_y, json!(140)).unwrap();
        assert_eq!((my.as_str(), py), ("clipboard.updateSettings", json!({"hasFixedAnchor": true, "fixedY": 140})));

        // 全语种翻译存在且非中文语种无中文回退泄漏
        for lang in ["zh", "zh-TW", "en", "ja", "ko", "ru", "pt-BR", "es", "de", "fr", "pl", "tr", "vi", "it", "id", "ar"] {
            let loc = SettingsI18n::from_tag(lang);
            let center_opt = pos_mode.choices.iter().find(|c| c.value == "center").unwrap();
            let center_lbl = loc.t_or_bilingual(center_opt.label_key, center_opt.fallback_zh, center_opt.fallback_en);
            assert!(!center_lbl.is_empty(), "empty center label for {lang}");
            for def in [pos_mode, win_w, win_h, lock_bounds] {
                let lbl = loc.t_or_bilingual(def.label_key, def.fallback_zh, def.fallback_en);
                let desc = loc.t_or_bilingual(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en);
                assert!(!lbl.is_empty(), "empty label for {} in {lang}", def.id);
                assert!(!desc.is_empty(), "empty desc for {} in {lang}", def.id);
                if lang != "zh" && lang != "zh-TW" {
                    assert_ne!(desc, def.desc_fallback_zh, "locale {lang} leaked zh desc for {}", def.id);
                }
            }
        }
    }

    #[test]
    fn issue_546_srch_def_cat_is_workbench_owned_without_breaking_global_search_or_choices() {
        let def = find_setting_by_id("srch-def-cat").expect("srch-def-cat must remain in schema");
        assert!(is_workbench_owned_setting(def.id));
        assert!(def.choices.len() >= 12);

        let zh_i18n = SettingsI18n::from_tag("zh-CN");
        let empty_domains = HashMap::new();

        // 1. 常规 search/general 视图下不重复输出静态 srch-def-cat（由工作台统一「呼出搜索默认范围」卡片接管）
        let gen_out = query_settings(
            &empty_domains,
            &zh_i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "general",
                view_mode: SettingsViewMode::Standard,
                ..Default::default()
            },
        );
        assert!(
            !gen_out.ordered_visible_items.iter().any(|d| d.id == "srch-def-cat"),
            "srch-def-cat must be omitted in normal search/general view to prevent duplicate controls"
        );

        // 2. Ctrl+K 全局搜索仍能精准检索到 srch-def-cat（含新增「常用搜索」「默认范围」关键词）
        for q in ["默认范围", "常用搜索", "defaultCategory", "defaultPinnedSearchId"] {
            let hit = query_settings(
                &empty_domains,
                &zh_i18n,
                &QueryFilter {
                    search_query: q,
                    ..Default::default()
                },
            );
            assert!(
                hit.ordered_visible_items.iter().any(|d| d.id == "srch-def-cat"),
                "global search '{q}' must still find srch-def-cat"
            );
        }

        // 3. 「仅看已修改」筛选下若用户改过 defaultCategory 仍可见
        let mut modified_domains = HashMap::new();
        modified_domains.insert("search".into(), json!({ "defaultCategory": "doc" }));
        let mod_out = query_settings(
            &modified_domains,
            &zh_i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "general",
                modified_only: true,
                ..Default::default()
            },
        );
        assert!(mod_out.ordered_visible_items.iter().any(|d| d.id == "srch-def-cat"));
    }

    #[test]
    fn gen_log_level_defaults_to_trace_and_includes_all_levels() {
        let def = find_setting_by_id("gen-log-level").expect("gen-log-level must exist");
        assert_eq!(def.domain, "general");
        assert_eq!(def.field_path, "logLevel");
        assert_eq!(default_value(def), json!("trace"));

        let choice_values: Vec<&str> = def.choices.iter().map(|c| c.value).collect();
        assert_eq!(choice_values, vec!["trace", "debug", "info", "warn", "error"]);

        let mut domains = HashMap::new();
        domains.insert("general".to_string(), json!({ "logLevel": "trace" }));
        assert!(!is_modified(&domains, def));

        domains.insert("general".to_string(), json!({ "logLevel": "info" }));
        assert!(is_modified(&domains, def));
    }
