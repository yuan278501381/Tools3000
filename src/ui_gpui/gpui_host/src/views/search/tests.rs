#[cfg(test)]
mod suite {
    use super::super::*;
    use super::super::query_pipeline::{
        has_explicit_file_service_syntax, query_has_content_syntax,
        resolve_empty_query_show_all_with_override,
        should_reject_viewport_open_for_empty_start_page,
    };

    #[test]
    fn rename_selects_stem_or_complete_directory_and_dotfile() {
        for (name, directory, stem) in [
            ("项目报告.pdf", false, "项目报告"),
            ("archive.tar.gz", false, "archive.tar"),
            (".gitignore", false, ".gitignore"),
            ("文档.2026", true, "文档.2026"),
            ("README", false, "README"),
        ] {
            assert_eq!(&name[..rename_stem_end(name, directory)], stem);
        }
    }

    #[test]
    fn canonical_backend_search_mode_never_emits_invalid_filename_token() {
        assert_eq!(canonical_backend_search_mode("name"), "name");
        assert_eq!(canonical_backend_search_mode("filename"), "name");
        assert_eq!(canonical_backend_search_mode("content"), "content");
        assert_eq!(canonical_backend_search_mode("both"), "both");
    }

    #[test]
    fn path_query_tokenizer_splits_backslash_and_whitespace() {
        assert!(query_requests_path_match("项目\\设计稿"));
        assert!(!query_requests_path_match("项目 设计稿"));
        assert_eq!(
            tokenize_search_query("项目\\设计稿"),
            vec!["项目".to_string(), "设计稿".to_string()]
        );
    }

    #[test]
    fn escape_dismiss_requires_unmodified_escape_key() {
        assert!(should_dismiss_on_escape("escape", false, false, false));
        assert!(should_dismiss_on_escape("Escape", false, false, false));
        assert!(!should_dismiss_on_escape("escape", true, false, false));
        assert!(!should_dismiss_on_escape("escape", false, true, false));
        assert!(!should_dismiss_on_escape("enter", false, false, false));
    }

    #[test]
    fn quick_calculator_evaluates_math_functions_radix_and_units() {
        let r1 = eval_quick_calculator("(12 + 8) * 3 - 4 / 2").expect("arith");
        assert_eq!(r1.copy_value, "58");
        assert_eq!(r1.equation_text, "(12 + 8) * 3 - 4 / 2 = 58");

        let r2 = eval_quick_calculator("0.1 + 0.2").expect("float precision");
        assert_eq!(r2.copy_value, "0.3");

        let r3 = eval_quick_calculator("sqrt(144) + abs(-5) + log10(100)").expect("funcs");
        assert_eq!(r3.copy_value, "19");

        let r4 = eval_quick_calculator("2^10").expect("power");
        assert_eq!(r4.copy_value, "1024");

        let r5 = eval_quick_calculator("255 to hex").expect("radix hex");
        assert_eq!(r5.display_value, "0xFF");
        assert_eq!(r5.bases.as_ref().unwrap().bin, "0b11111111");

        let r6 = eval_quick_calculator("0xFF").expect("hex literal");
        assert_eq!(r6.copy_value, "255");
        assert_eq!(r6.bases.as_ref().unwrap().hex, "0xFF");

        let r7 = eval_quick_calculator("0b1010 + 6").expect("bin literal");
        assert_eq!(r7.copy_value, "16");

        let r8 = eval_quick_calculator("1024mb to gb").expect("storage unit");
        assert_eq!(r8.display_value, "1 GB");

        let r9 = eval_quick_calculator("37c to f").expect("temp unit");
        assert_eq!(r9.display_value, "98.6 °F");

        let r10 = eval_quick_calculator("cos(0) + sin(0)").expect("trig");
        assert_eq!(r10.copy_value, "1");

        let r11 = eval_quick_calculator("ln(e)").expect("ln(e)");
        assert_eq!(r11.copy_value, "1");
    }

    #[test]
    fn quick_calculator_supports_new_scientific_functions_and_yard_unit() {
        assert_eq!(eval_quick_calculator("sign(-42)").unwrap().copy_value, "-1");
        assert_eq!(eval_quick_calculator("sign(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("sign(99)").unwrap().copy_value, "1");
        assert_eq!(eval_quick_calculator("trunc(-3.9)").unwrap().copy_value, "-3");
        assert_eq!(eval_quick_calculator("trunc(4.8)").unwrap().copy_value, "4");
        assert_eq!(eval_quick_calculator("atan2(0, 1)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("sinh(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("cosh(0)").unwrap().copy_value, "1");
        assert_eq!(eval_quick_calculator("tanh(0)").unwrap().copy_value, "0");
        assert_eq!(eval_quick_calculator("10yd to m").unwrap().display_value, "9.144 m");
        assert_eq!(eval_quick_calculator("1 yd to ft").unwrap().display_value, "3 ft");
    }

    #[test]
    fn quick_calculator_never_false_positives_on_files_dates_ips_or_plain_numbers() {
        assert!(eval_quick_calculator("2026-12-03").is_none());
        assert!(eval_quick_calculator("2026/12/03").is_none());
        assert!(eval_quick_calculator("192.168.1.1").is_none());
        assert!(eval_quick_calculator("v1.2.3").is_none());
        assert!(eval_quick_calculator("12345").is_none());
        assert!(eval_quick_calculator("项目\\设计稿").is_none());
        assert!(eval_quick_calculator("README.md").is_none());
        assert!(eval_quick_calculator("ext:png").is_none());
        assert!(eval_quick_calculator("app:code").is_none());
    }

    #[test]
    fn windows_filetime_formats_accurately_for_utc_and_local() {
        // 2026-12-14 01:30:00 UTC => Unix 1797211800 => FILETIME = 116444736000000000 + 1797211800 * 10_000_000
        let unix_secs: u64 = 1_797_211_800;
        let ft = FILETIME_UNIX_EPOCH_TICKS + unix_secs * FILETIME_TICKS_PER_SEC;
        assert_eq!(
            format_windows_filetime_utc(ft).as_deref(),
            Some("2026-12-14 01:30")
        );
        let local = format_windows_filetime_local(ft).expect("local formatted");
        assert_eq!(local.len(), 16);
        assert!(local.starts_with("2026-12-14 ") || local.starts_with("2026-12-13 "));
        assert!(format_windows_filetime_utc(0).is_none());
        assert!(format_windows_filetime_utc(FILETIME_UNIX_EPOCH_TICKS).is_none());
    }

    #[test]
    fn highlight_ranges_handle_ascii_and_cjk_safely() {
        let kws = extract_highlight_keywords("ext:rs 搜索 Report !draft");
        assert_eq!(kws, vec!["搜索".to_string(), "report".to_string()]);

        let text = "年度搜索_Final_REPORT.docx";
        let ranges = compute_highlight_ranges(text, &kws);
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].clone()], "搜索");
        assert_eq!(&text[ranges[1].clone()], "REPORT");
    }

    #[test]
    fn folder_scope_injection_guards_or_branches() {
        let scope = normalize_folder_scope_path("D:/Work/Proj/").unwrap();
        assert_eq!(scope, "D:\\Work\\Proj");
        let q = apply_folder_scope_to_query("ext:rs | ext:toml", &scope);
        assert_eq!(q, "\"D:\\Work\\Proj\\\" ext:rs | \"D:\\Work\\Proj\\\" ext:toml");
    }

    #[test]
    fn base64_png_data_uri_decodes_to_gpui_image() {
        // 最小合法 1x1 透明 PNG
        let png_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let img = decode_icon_data_uri(png_uri).expect("valid png decoded");
        assert_eq!(img.format, ImageFormat::Png);
        assert!(!img.bytes.is_empty());
        assert!(decode_icon_data_uri("").is_none());
    }

    #[test]
    fn categories_and_syntax_guide_cover_full_production_specs() {
        assert_eq!(SEARCH_CATEGORIES.len(), 14);
        assert_eq!(PRIMARY_CATEGORY_VISIBLE_LIMIT, 7);
        let primary_ids: Vec<&str> = SEARCH_CATEGORIES
            .iter()
            .take(PRIMARY_CATEGORY_VISIBLE_LIMIT)
            .map(|c| c.id)
            .collect();
        assert_eq!(
            primary_ids,
            vec!["all", "app", "file", "folder", "bookmark", "system", "content"]
        );
        let sys = SEARCH_CATEGORIES.iter().find(|c| c.id == "system").unwrap();
        assert_eq!(sys.prefix, "cmd:");
        let lnk = SEARCH_CATEGORIES.iter().find(|c| c.id == "shortcut").unwrap();
        assert_eq!(lnk.prefix, "lnk:");
        assert_eq!(detect_explicit_category_from_query("file:report"), Some("file"));
        assert_eq!(strip_leading_category_prefix("file:report"), "report");
        assert!(is_local_only_prefix_query("env", "system"));
        assert_eq!(
            compose_backend_query("env", "system", None, None),
            "cmd:env"
        );
        assert_eq!(detect_explicit_category_from_query("cmd:env"), Some("system"));
        assert_eq!(detect_explicit_category_from_query("lnk:微信"), Some("shortcut"));
        assert_eq!(detect_explicit_category_from_query("shortcut:vscode"), Some("shortcut"));
        assert_eq!(detect_explicit_category_from_query("快捷方式:桌面"), Some("shortcut"));
        assert_eq!(strip_leading_category_prefix("cmd:env"), "env");
        assert_eq!(strip_leading_category_prefix("lnk:微信"), "微信");
        assert_eq!(strip_leading_category_prefix("快捷方式:桌面"), "桌面");
        assert_eq!(
            format_relative_dir_in_scope("D:\\Work\\Sub", Some("D:\\Work")),
            ".\\Sub"
        );
        assert_eq!(localize_index_phase("syncing"), "正在同步变更");
        assert!(SYNTAX_GUIDE_ITEMS.len() >= 43);
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "dc:thisweek"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "wfn:Cargo.toml"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "后缀:pdf;docx"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "lnk:code"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "sizedupe: size:>1mb"));
        assert!(SYNTAX_GUIDE_ITEMS.iter().any(|i| i.example == "dupe: *.pdf"));
        assert!(has_search_scope_prefix("dupe:"));
        assert!(has_search_scope_prefix("sizedupe: ext:mp4;mkv"));
        assert!(has_search_scope_prefix("同大小: 报告"));
        assert!(has_search_scope_prefix("重复: *.pdf"));
        assert_eq!(
            compose_backend_query("sizedupe:", "video", None, None),
            "video: sizedupe:"
        );
        assert_eq!(
            compose_backend_query("dupe: *.pdf", "doc", None, None),
            "doc: dupe: *.pdf"
        );
        assert_eq!(
            compose_backend_query("dm:today", "doc", None, None),
            "doc: dm:today"
        );
        assert_eq!(
            compose_backend_query("size:>10mb", "doc", None, None),
            "doc: size:>10mb"
        );
        assert_eq!(
            compose_backend_query("wechat", "shortcut", None, None),
            "lnk: wechat"
        );
        assert_eq!(visual_category_for_ext("server.ts", false), "code");
        assert_eq!(visual_category_for_ext("clip.m2ts", false), "video");
        assert_eq!(visual_category_for_ext("WeChat.lnk", false), "shortcut");
        assert_eq!(visual_category_for_ext("Steam.url", false), "shortcut");
        assert_eq!(SYNTAX_TABS.len(), 5);
        assert_eq!(HOME_QUICK_EXAMPLES.len(), 6);
        assert!(is_initializing_error_text("Search service initializing"));
        assert!(is_initializing_error_text("starting index daemon"));
        assert!(!is_initializing_error_text("permission denied"));
    }

    #[test]
    fn parse_hit_preserves_filetime_snippets_and_never_drops_unlisted_extensions() {
        let ft = FILETIME_UNIX_EPOCH_TICKS + 1_797_211_800u64 * FILETIME_TICKS_PER_SEC;
        let sample = json!({
            "name": "方案.ofd",
            "path": "D:\\Docs\\方案.ofd",
            "isDirectory": false,
            "size": 2048,
            "lastWriteTime": ft,
            "runCount": 4,
            "snippets": [
                { "lineNumber": 12, "lineContent": "第一条命中" },
                { "lineNumber": 48, "lineContent": "第二条命中" }
            ]
        });
        let hit = parse_hit_from_json(&sample).expect("parsed");
        assert_eq!(hit.name, "方案.ofd");
        assert_eq!(hit.run_count, 4);
        assert_eq!(hit.snippets.len(), 2);
        assert_eq!(hit.snippets[0].line_number, 12);
        assert_ne!(hit.modified_label, "全盘索引");
        assert_eq!(hit.modified_label.len(), 16);
    }

    #[test]
    fn explicit_cancel_never_races_against_non_empty_replacement_query() {
        assert!(!should_dispatch_explicit_cancel_before_query(true, false));
        assert!(!should_dispatch_explicit_cancel_before_query(false, false));
        assert!(!should_dispatch_explicit_cancel_before_query(false, true));
        assert!(should_dispatch_explicit_cancel_before_query(true, true));
    }

    #[test]
    fn adaptive_search_debounce_matches_query_tier() {
        assert_eq!(resolve_search_debounce_ms("", "all", "name"), 0);
        assert_eq!(resolve_search_debounce_ms("   ", "all", "name"), 0);
        assert_eq!(resolve_search_debounce_ms("docs\\design", "all", "name"), 65);
        assert_eq!(resolve_search_debounce_ms("content:password", "all", "name"), 180);
        assert_eq!(resolve_search_debounce_ms("report", "content", "name"), 180);
        assert_eq!(resolve_search_debounce_ms("report", "all", "both"), 180);
    }

    #[test]
    fn empty_home_sections_are_hidden_by_default_and_configurable() {
        let def = SearchUserSettings::default();
        assert!(!def.empty_query_show_all);
        assert_eq!(def.empty_query_mode, "quick_launch");
        assert!(def.exclude_system_metadata);
        assert!(!def.style_preset_chosen);
        assert!(def.hidden_categories.is_empty());
        assert!(!def.show_pinned_on_empty);
        assert!(!def.show_history_on_empty);
        assert!(!def.keep_window_resident);
        assert_eq!(def.default_search_mode, "name");
        assert_eq!(def.ranking_profile, "balanced_frecency");
    }

    #[test]
    fn viewport_payload_forwards_max_results_disabled_types_and_independent_excludes() {
        let settings = SearchUserSettings {
            exclude_hidden: true,
            exclude_system: false,
            max_results: 350,
            disabled_result_types: vec!["bookmark".into(), "web".into()],
            ..Default::default()
        };

        let payload = compose_viewport_open_payload(&settings, 42, "report");
        assert_eq!(payload["excludeHidden"], json!(true));
        assert_eq!(payload["excludeSystem"], json!(false));
        assert_eq!(payload["maxResults"], json!(350));
        assert_eq!(payload["disabledResultTypes"], json!(["bookmark", "web"]));
    }

    #[test]
    fn remote_settings_sync_preserves_custom_max_results_and_detects_all_changes() {
        let mut settings = SearchUserSettings::default();
        let before = RemoteSearchSyncSnapshot::capture(&settings, "name", "all");

        // 顶层 maxResults = 350 不应被 uiPreferences.maxResultLimit = 200 覆写 (P2-3)
        apply_remote_settings_to_struct(
            &mut settings,
            &json!({
                "maxResults": 350,
                "pinyinEnabled": false,
                "excludeHidden": true,
                "excludeSystem": false,
                "iconStyle": "vector",
                "uiPreferences": {
                    "maxResultLimit": 200,
                    "excludeGitAndModules": false
                }
            }),
        );
        assert_eq!(settings.max_results, 350);
        assert!(!settings.pinyin_enabled);
        assert!(settings.exclude_hidden);
        assert!(!settings.exclude_system);
        assert!(!settings.exclude_git_and_modules);
        assert_eq!(settings.icon_style, "vector");

        let after = RemoteSearchSyncSnapshot::capture(&settings, "name", "all");
        assert!(before.needs_requery(&after));
        assert!(before.needs_redraw(&after));

        // 仅修改 iconStyle 或 webSearch 应触发重绘但不强制重搜
        let mut s2 = settings.clone();
        s2.icon_style = "native".into();
        let snap_icon = RemoteSearchSyncSnapshot::capture(&s2, "name", "all");
        assert!(!after.needs_requery(&snap_icon));
        assert!(after.needs_redraw(&snap_icon));
    }

    #[test]
    fn custom_content_formats_clean_stale_disabled_entries_on_add_and_remove() {
        let mut custom = Vec::new();
        let mut disabled = vec!["foo".to_string(), "bar".to_string()];

        let (added, dis_changed) = add_custom_content_formats(&mut custom, &mut disabled, ".FOO, baz");
        assert_eq!(added, 2);
        assert!(dis_changed);
        assert_eq!(custom, vec!["foo".to_string(), "baz".to_string()]);
        assert_eq!(disabled, vec!["bar".to_string()]);

        disabled.push("baz".to_string());
        remove_custom_content_format_entry(&mut custom, &mut disabled, "BAZ");
        assert_eq!(custom, vec!["foo".to_string()]);
        assert_eq!(disabled, vec!["bar".to_string()]);
    }

    #[test]
    fn drive_filter_guard_prevents_deselecting_last_remaining_drive() {
        let all = vec!["C".to_string(), "D".to_string()];
        // 全选态取消 D -> 仅剩 C
        let step1 = toggle_drive_selection(&[], &all, "d").expect("deselect D");
        assert_eq!(step1, vec!["C".to_string()]);
        // 仅剩 C 时再取消 C -> 被护栏拦截，防止反转为全盘
        assert!(toggle_drive_selection(&step1, &all, "c").is_err());
        // 单盘机器全选态取消唯一盘 -> 被护栏拦截
        assert!(toggle_drive_selection(&[], &["C".to_string()], "C").is_err());
        // 重新勾选 D -> 满盘归一化为空数组（全选语义）
        let step2 = toggle_drive_selection(&step1, &all, "D").expect("reselect D");
        assert!(step2.is_empty());
    }

    #[test]
    fn explicit_content_search_never_triggers_on_empty_or_media_categories() {
        // 默认文件名模式下，普通词绝不触发慢速全文扫描
        assert!(!is_effective_content_search("env", "all", "name"));
        assert!(!is_effective_content_search("环境变量", "all", "name"));
        // 显式指定全文分类或 content: 语法必触发
        assert!(is_effective_content_search("环境变量", "content", "name"));
        assert!(is_effective_content_search("content:环境变量", "all", "name"));
        assert!(is_effective_content_search("内容:预算", "all", "name"));
        // 即使在 both 模式下，空输入与视频/图片/音频/压缩包/文件夹/系统/应用/书签也绝不走 500 条正文扫描
        assert!(!is_effective_content_search("", "all", "both"));
        assert!(!is_effective_content_search("video:", "video", "both"));
        assert!(!is_effective_content_search("mp4", "video", "both"));
        assert!(!is_effective_content_search("pic:", "image", "both"));
        assert!(!is_effective_content_search("doc:", "doc", "both"));
        assert!(!is_effective_content_search("env", "system", "both"));
        // 非空文本查询在 both 下保留兼容
        assert!(is_effective_content_search("report", "all", "both"));
        assert!(is_effective_content_search("report", "doc", "both"));
    }

    #[test]
    fn progressive_content_sort_preserves_pinned_system_settings_at_top() {
        let mut pinned = parse_hit_from_json(&json!({
            "name": "编辑系统环境变量",
            "path": "cmd://env",
            "resultType": "command",
            "isSystemSetting": true,
            "topHitPinned": true
        }))
        .unwrap();
        pinned.content_relevance_tier = Some(5);
        let mut file_hit = parse_hit_from_json(&json!({
            "name": ".env",
            "path": "C:\\repo\\.env",
            "resultType": "file",
            "topHitPinned": false
        }))
        .unwrap();
        file_hit.content_relevance_tier = Some(0);
        let mut hits = vec![file_hit, pinned];
        sort_progressive_content_hits(&mut hits);
        assert_eq!(hits[0].name, "编辑系统环境变量");
        assert!(hits[0].top_hit_pinned);
    }

    #[test]
    fn extract_leading_existing_dir_scope_handles_spaces_quotes_and_cjk_safely() {
        let unique = format!(
            "Tools3000_SpaceScope_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(unique);
        // 同时建立同名短前缀兄弟目录 `Adobe` 与 `Adobe Photoshop 2026`，验证防腰斩保护
        let short_prefix_dir = root.join("Program Files").join("Adobe");
        let space_dir = root.join("Program Files").join("Adobe Photoshop 2026");
        let cjk_dir = root.join("项目 资料").join("设计 稿件");
        let sample_file = space_dir.join("banner file.psd");
        std::fs::create_dir_all(&short_prefix_dir).expect("create short_prefix_dir");
        std::fs::create_dir_all(&space_dir).expect("create space_dir");
        std::fs::create_dir_all(&cjk_dir).expect("create cjk_dir");
        std::fs::write(&sample_file, b"demo").expect("create sample_file");

        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _guard = TempDirGuard(root);

        let expected_space = normalize_folder_scope_path(&space_dir.to_string_lossy()).unwrap();
        let expected_cjk = normalize_folder_scope_path(&cjk_dir.to_string_lossy()).unwrap();

        // 1. 裸路径 + 尾随空格 -> 提取最长含空格目录，剩余为空
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_space} ")),
            Some((expected_space.clone(), String::new()))
        );

        // 2. 裸路径 + 空格 + 关键词 -> 提取最长含空格目录并保留剩余查询词
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_space} psd *.png")),
            Some((expected_space.clone(), "psd *.png".to_string()))
        );

        // 3. 裸路径末尾带反斜杠/正斜杠 + 空格 + 关键词
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_space}\\ report")),
            Some((expected_space.clone(), "report".to_string()))
        );
        let forward_slash = expected_space.replace('\\', "/");
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{forward_slash}/ *.psd")),
            Some((expected_space.clone(), "*.psd".to_string()))
        );

        // 4. 双引号包裹路径 + 空格 / 关键词
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("\"{expected_space}\" ")),
            Some((expected_space.clone(), String::new()))
        );
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("\"{expected_space}\" psd")),
            Some((expected_space.clone(), "psd".to_string()))
        );

        // 5. 中文带空格路径（UTF-8 边界安全）
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{expected_cjk} 方案")),
            Some((expected_cjk, "方案".to_string()))
        );

        // 6. 保护条件：无后续空白（含同名短前缀兄弟目录时绝不腰斩）/ 双引号后无空白 / 普通文件 / 不存在目录绝不误触发
        assert_eq!(extract_leading_existing_dir_scope(&expected_space), None);
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("\"{expected_space}\"")),
            None
        );
        assert_eq!(
            extract_leading_existing_dir_scope(&format!("{} psd", sample_file.to_string_lossy())),
            None
        );
        assert_eq!(
            extract_leading_existing_dir_scope("Z:\\No Such Dir 2026\\Sub psd"),
            None
        );
        assert_eq!(extract_leading_existing_dir_scope("plain query text"), None);
    }

    #[test]
    fn resolve_hit_scope_folder_distinguishes_dirs_files_and_non_disk_items() {
        let dir_hit = parse_hit_from_json(&json!({
            "name": "Adobe Photoshop 2026",
            "path": "C:\\Program Files\\Adobe\\Adobe Photoshop 2026",
            "isDirectory": true,
            "resultType": "file"
        }))
        .unwrap();
        assert_eq!(
            SearchAppView::resolve_hit_scope_folder(&dir_hit).as_deref(),
            Some("C:\\Program Files\\Adobe\\Adobe Photoshop 2026")
        );

        let file_hit = parse_hit_from_json(&json!({
            "name": "banner.psd",
            "path": "C:\\Program Files\\Adobe\\Adobe Photoshop 2026\\banner.psd",
            "isDirectory": false,
            "resultType": "file"
        }))
        .unwrap();
        assert_eq!(
            SearchAppView::resolve_hit_scope_folder(&file_hit).as_deref(),
            Some("C:\\Program Files\\Adobe\\Adobe Photoshop 2026")
        );

        let bm_hit = parse_hit_from_json(&json!({
            "name": "GitHub",
            "path": "https://github.com",
            "resultType": "bookmark"
        }))
        .unwrap();
        assert!(SearchAppView::resolve_hit_scope_folder(&bm_hit).is_none());
    }

    #[test]
    fn settings_fetch_singleflight_coalesces_eight_concurrent_calls_to_one_in_flight_plus_one_trailing() {
        let mut sf = SettingsFetchSingleflight::default();
        assert!(!sf.is_in_flight());

        // 同毫秒爆发 8 次 fetch_remote_settings：仅第 1 次获得在途派发权，其余 7 次折叠为 1 次尾随重跑
        let mut dispatched = 0usize;
        for _ in 0..8 {
            if sf.begin_or_coalesce() {
                dispatched += 1;
            }
        }
        assert_eq!(dispatched, 1);
        assert!(sf.is_in_flight());

        // 第 1 次在途回包后：清空在途标记并精准放行最多 1 次尾随补拉
        assert!(sf.finish_and_take_pending());
        assert!(!sf.is_in_flight());

        // 发起尾随补拉；若期间无新触发，回包后彻底空闲不再重跑
        assert!(sf.begin_or_coalesce());
        assert!(sf.is_in_flight());
        assert!(!sf.finish_and_take_pending());
        assert!(!sf.is_in_flight());

        // 空闲态下无 pending 时调用 finish_and_take_pending 保持幂等安全
        assert!(!sf.finish_and_take_pending());
        assert!(!sf.is_in_flight());
    }

    #[test]
    fn honest_empty_index_state_guards_against_startup_flicker_and_detects_zero_records() {
        // 1. 未拿到 getDbStats 有效回包前绝不误报空库（消除开窗闪烁）
        assert!(!is_honest_empty_index_state(
            true, false, false, false, false, false, false, "idle", 0
        ));

        // 2. 离线态、初始化中、查询中、重建中或正在扫描/同步阶段均不误报空库
        assert!(!is_honest_empty_index_state(
            false, true, false, false, false, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, true, false, false, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, true, false, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, true, false, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, true, false, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, false, true, "idle", 0
        ));
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, false, false, "scanning", 0
        ));

        // 3. 索引记录非空时绝不报空库
        assert!(!is_honest_empty_index_state(
            true, true, false, false, false, false, false, "idle", 128_000
        ));

        // 4. 在线 + 已拿有效 stats + 非扫描/非重建 + phase 为 idle/ready/空 + 0 条记录 => 诚实空库态
        assert!(is_honest_empty_index_state(
            true, true, false, false, false, false, false, "idle", 0
        ));
        assert!(is_honest_empty_index_state(
            true, true, false, false, false, false, false, "ready", 0
        ));
        assert!(is_honest_empty_index_state(
            true, true, false, false, false, false, false, "", 0
        ));
    }

    #[test]
    fn issue_318_empty_query_start_page_guards_cold_start_sync_and_stale_viewport() {
        // 1. 冷启联机且空输入无目录作用域，未收到首次 getSettings 前必须延迟首搜
        assert!(should_defer_initial_empty_search(true, "", false, false));
        assert!(should_defer_initial_empty_search(true, "   ", false, false));
        // 收到首次配置后、带初始词/目录作用域或离线时不延迟
        assert!(!should_defer_initial_empty_search(true, "", false, true));
        assert!(!should_defer_initial_empty_search(true, "report", false, false));
        assert!(!should_defer_initial_empty_search(true, "", true, false));
        assert!(!should_defer_initial_empty_search(false, "", false, false));

        // 2. ViewportOpened 空态守卫：仅当空输入 + 无目录作用域 + all 分类 + 设为快捷启动页时拦截过时全盘回包
        assert!(should_reject_viewport_open_for_empty_start_page("", false, "all", false));
        assert!(should_reject_viewport_open_for_empty_start_page("   ", false, "all", false));
        assert!(!should_reject_viewport_open_for_empty_start_page("", false, "all", true));
        assert!(!should_reject_viewport_open_for_empty_start_page("lnk:", false, "all", false));
        assert!(!should_reject_viewport_open_for_empty_start_page("", true, "all", false));
        assert!(!should_reject_viewport_open_for_empty_start_page("", false, "shortcut", false));

        // 3. RemoteSearchSyncSnapshot 必须感知 empty_query_show_all、exclude_system_metadata、hidden_categories 与启动页子开关变更
        let mut s_all = SearchUserSettings {
            empty_query_show_all: true,
            ..Default::default()
        };
        let snap_all = RemoteSearchSyncSnapshot::capture(&s_all, "name", "all");
        s_all.empty_query_show_all = false;
        let snap_start = RemoteSearchSyncSnapshot::capture(&s_all, "name", "all");
        assert!(snap_all.needs_requery(&snap_start));
        assert!(snap_all.needs_redraw(&snap_start));

        let mut s_meta = s_all.clone();
        s_meta.exclude_system_metadata = false;
        assert!(snap_start.needs_requery(&RemoteSearchSyncSnapshot::capture(&s_meta, "name", "all")));

        let mut s_hid = s_all.clone();
        s_hid.hidden_categories = vec!["code".into()];
        let snap_hid = RemoteSearchSyncSnapshot::capture(&s_hid, "name", "all");
        assert!(!snap_start.needs_requery(&snap_hid));
        assert!(snap_start.needs_redraw(&snap_hid));

        let mut s_pin = s_all.clone();
        s_pin.show_pinned_on_empty = true;
        let snap_pin = RemoteSearchSyncSnapshot::capture(&s_pin, "name", "all");
        assert!(!snap_start.needs_requery(&snap_pin));
        assert!(snap_start.needs_redraw(&snap_pin));

        // 4. 本地点击切换后的短窗口保护：防止在途旧 getSettings 闪回覆盖，一旦远端追平即自动清除保护
        let now = Instant::now();
        let mut ov = Some((false, now));
        assert!(!resolve_empty_query_show_all_with_override(true, &mut ov, now + Duration::from_millis(200)));
        assert!(ov.is_some());
        assert!(!resolve_empty_query_show_all_with_override(false, &mut ov, now + Duration::from_millis(300)));
        assert!(ov.is_none());
        let mut ov_expired = Some((false, now));
        assert!(resolve_empty_query_show_all_with_override(true, &mut ov_expired, now + Duration::from_secs(3)));
        assert!(ov_expired.is_none());
    }

    #[test]
    fn shortcut_hit_parses_metadata_and_supports_disk_scope_and_admin_launch() {
        let hit = parse_hit_from_json(&json!({
            "name": "Visual Studio Code.lnk",
            "path": "C:\\Users\\Demo\\Desktop\\Visual Studio Code.lnk",
            "resultType": "shortcut",
            "isDirectory": false,
            "size": 1536
        }))
        .expect("shortcut parsed");
        assert_eq!(hit.result_type, "shortcut");
        assert_eq!(hit.category, "shortcut");
        assert_eq!(hit.ext_label, "LNK");
        assert!(can_run_as_admin_hit(&hit));
        assert_eq!(
            SearchAppView::resolve_hit_scope_folder(&hit).as_deref(),
            Some("C:\\Users\\Demo\\Desktop")
        );
    }

    #[test]
    fn prefs_first_run_hint_avoids_cold_start_flicker_and_retires_once_discovered() {
        // 联机冷启尚未收到首包配置前绝不提前闪亮，防老用户闪烁
        assert!(!should_show_prefs_first_run_hint(true, false, false, false));
        // 首包落定且从未点过设置 -> 亮起首次主题色胶囊 + 提示点
        assert!(should_show_prefs_first_run_hint(true, true, false, false));
        // 离线预览模式未看过也正常展示首次醒目态
        assert!(should_show_prefs_first_run_hint(false, false, false, false));
        // 设置抽屉已展开或已点击过一次 -> 永久退去首次醒目态，回归低调常驻「设置」胶囊
        assert!(!should_show_prefs_first_run_hint(true, true, false, true));
        assert!(!should_show_prefs_first_run_hint(true, true, true, false));
    }

    #[test]
    fn issue_541_pipe_or_syntax_detection_handles_adjacent_and_isolated_pipes() {
        // 1. 孤立/尾随/连续 `|` 与无空格 `a|b` 绝不误判为文件服务语法或正文语法
        for plain in ["wms |", "wms | erp", "|", "| |", "|||", "a|b"] {
            assert!(
                !has_explicit_file_service_syntax(plain),
                "unexpected file-service match for '{plain}'"
            );
            assert!(
                !query_has_content_syntax(plain),
                "unexpected content-syntax match for '{plain}'"
            );
        }

        // 2. 带 `|` 的显式文件/快捷方式/正文语法必须精准命中（含无空格紧贴 `|` 与引号内 `|`）
        for file_q in [
            "doc:foo | bar",
            "wms | ext:pdf",
            "wms|ext:pdf",
            "|ext:pdf",
            "wms | lnk:app",
            "\"a|b\" shortcut:foo",
            "content:foo | bar",
            "wms|content:bar",
        ] {
            assert!(
                has_explicit_file_service_syntax(file_q),
                "expected file-service syntax match for '{file_q}'"
            );
        }
        assert!(query_has_content_syntax("content:foo | bar"));
        assert!(query_has_content_syntax("wms|content:bar"));
        assert_eq!(
            tokenize_quote_aware("\"a|b\" shortcut:foo"),
            vec!["\"a|b\"".to_string(), "shortcut:foo".to_string()]
        );
    }

    #[test]
    fn issue_546_default_launch_scope_resolves_category_pinned_and_graceful_fallback() {
        // 1. 初始默认 -> 全部 ("all")
        let mut s = SearchUserSettings::default();
        assert_eq!(
            resolve_default_launch_scope(&s),
            ResolvedDefaultLaunchScope::Category("all")
        );

        // 2. 指定默认内置分类 -> 命中对应分类
        s.default_category = "doc".into();
        assert_eq!(
            resolve_default_launch_scope(&s),
            ResolvedDefaultLaunchScope::Category("doc")
        );

        // 3. 指定默认常用搜索且存在于 pinned_searches -> 常用搜索优先于 default_category
        let pinned_design = PinnedSearchItem {
            id: "pin-design".into(),
            name: "项目设计稿".into(),
            query: "*.psd".into(),
            folder_scope: Some("D:\\Work\\Design".into()),
            category: Some("image".into()),
            search_mode: Some("name".into()),
        };
        s.pinned_searches = vec![pinned_design.clone()];
        s.default_pinned_search_id = "pin-design".into();
        assert_eq!(
            resolve_default_launch_scope(&s),
            ResolvedDefaultLaunchScope::PinnedSearch(pinned_design.clone())
        );

        // 4. 常用搜索被删除后 -> 优雅回退至 default_category ("doc")
        s.pinned_searches.clear();
        assert_eq!(
            resolve_default_launch_scope(&s),
            ResolvedDefaultLaunchScope::Category("doc")
        );

        // 5. 若 default_category 已被用户隐藏或设为非法值 -> 最终兜底 "all"
        s.hidden_categories = vec!["doc".into()];
        assert_eq!(
            resolve_default_launch_scope(&s),
            ResolvedDefaultLaunchScope::Category("all")
        );
        s.hidden_categories.clear();
        s.default_category = "nonexistent".into();
        assert_eq!(
            resolve_default_launch_scope(&s),
            ResolvedDefaultLaunchScope::Category("all")
        );

        // 6. apply_remote_settings_to_struct 完整解析顶层与 uiPreferences 镜像字段
        let mut loaded = SearchUserSettings::default();
        apply_remote_settings_to_struct(
            &mut loaded,
            &json!({
                "defaultCategory": "code",
                "defaultPinnedSearchId": "pin-rs",
                "pinnedSearches": [{
                    "id": "pin-rs",
                    "name": "Rust 源码",
                    "query": "ext:rs",
                    "folderScope": "C:\\repo\\Tools3000",
                    "category": "code",
                    "searchMode": "name"
                }]
            }),
        );
        assert_eq!(loaded.default_category, "code");
        assert_eq!(loaded.default_pinned_search_id, "pin-rs");
        assert_eq!(loaded.pinned_searches.len(), 1);
        match resolve_default_launch_scope(&loaded) {
            ResolvedDefaultLaunchScope::PinnedSearch(item) => {
                assert_eq!(item.id, "pin-rs");
                assert_eq!(item.query, "ext:rs");
                assert_eq!(item.folder_scope.as_deref(), Some("C:\\repo\\Tools3000"));
                assert_eq!(resolved_pinned_search_category(&item), "code");
            }
            other => panic!("expected PinnedSearch, got {other:?}"),
        }

        // 7. RemoteSearchSyncSnapshot：后台修改 default_category / default_pinned_search_id 仅触发重绘，绝不触发后台重搜
        let snap_before = RemoteSearchSyncSnapshot::capture(&loaded, "name", "all");
        loaded.default_category = "app".into();
        loaded.default_pinned_search_id.clear();
        let snap_after = RemoteSearchSyncSnapshot::capture(&loaded, "name", "all");
        assert!(!snap_before.needs_requery(&snap_after));
        assert!(snap_before.needs_redraw(&snap_after));
    }

    #[test]
    fn issue_546_default_launch_scope_respects_explicit_args_nonempty_input_web_engine_and_demand_start() {
        // 1. 仅无参热键呼出 + 空输入 + 无目录作用域 + 非网页引擎态才允许套用默认范围
        assert!(should_apply_default_launch_scope(false, false, "", None, false));
        assert!(should_apply_default_launch_scope(false, false, "   ", None, false));

        // 2. 显式目录作用域（资源管理器右键）或既有目录作用域胶囊优先，绝不覆盖
        assert!(!should_apply_default_launch_scope(false, true, "", None, false));
        assert!(!should_apply_default_launch_scope(
            false,
            false,
            "",
            Some("D:\\Work"),
            false
        ));

        // 3. 显式 initial_query 优先，绝不覆盖
        assert!(!should_apply_default_launch_scope(true, false, "", None, false));

        // 4. 窗口隐藏前输入框非空（用户留有正在查的内容），再次呼出绝不洗掉用户输入
        assert!(!should_apply_default_launch_scope(
            false,
            false,
            "report 2026",
            None,
            false
        ));

        // 5. 当前处于网页引擎胶囊态，绝不覆盖
        assert!(!should_apply_default_launch_scope(false, false, "", None, true));

        // 6. DEMAND_START 红线：默认分类为离线类（应用/书签/系统）或快捷启动页全部时绝不唤醒文件索引服务；
        //    默认分类为文件类（如文档）或带磁盘作用域的常用搜索，仅在用户显式呼出窗口时才按需唤醒
        let s = SearchUserSettings {
            empty_query_show_all: false,
            ..Default::default()
        };
        assert!(!should_warmup_service_on_window_show(&s, "", false, "all", "name"));
        assert!(!should_warmup_service_on_window_show(&s, "", false, "app", "name"));
        assert!(!should_warmup_service_on_window_show(&s, "", false, "bookmark", "name"));
        assert!(!should_warmup_service_on_window_show(&s, "", false, "system", "name"));
        assert!(should_warmup_service_on_window_show(&s, "", false, "doc", "name"));
        assert!(should_warmup_service_on_window_show(&s, "*.psd", true, "image", "name"));
    }

    #[test]
    fn round2b_viewport_open_rpc_response_never_loops_initializing_on_local_offline_degradation() {
        let q = Arc::new(Mutex::new(VecDeque::new()));

        // 1. 服务唤醒失败降级 local_offline：绝不置 initializing=true，保留本地应用命中并透出友好错误提示
        SearchAppView::handle_viewport_open_rpc_response(
            json!({
                "success": true,
                "available": false,
                "status": "local_offline",
                "sessionId": 0,
                "sessionMode": "local_offline",
                "totalMatched": 1,
                "serviceError": "failed to start search service on demand",
                "results": [
                    {
                        "name": "记事本",
                        "path": r"C:\Windows\System32\notepad.exe",
                        "resultType": "app",
                        "isDirectory": false
                    }
                ]
            }),
            7,
            false,
            &q,
        );
        let msg = q.lock().unwrap().pop_front().expect("ViewportOpened queued");
        match msg {
            AsyncUiUpdate::ViewportOpened {
                seq,
                initializing,
                busy,
                error,
                first_page,
                ..
            } => {
                assert_eq!(seq, 7);
                assert!(!initializing, "local_offline must never leave initializing=true");
                assert!(!busy);
                assert!(error.is_some(), "degraded local_offline must surface friendly error banner");
                assert_eq!(first_page.len(), 1);
                assert_eq!(first_page[0].name, "记事本");
            }
            _ => panic!("expected ViewportOpened"),
        }

        // 2. 真实冷启初始化中：initializing=true 且不吞掉 pinnedResults（本地应用/设置/书签优先呈现）
        SearchAppView::handle_viewport_open_rpc_response(
            json!({
                "success": true,
                "available": false,
                "status": "starting",
                "initializing": true,
                "pinnedResults": [
                    {
                        "name": "系统设置",
                        "path": "cmd://windows_settings",
                        "resultType": "command",
                        "isDirectory": false
                    }
                ],
                "results": []
            }),
            8,
            false,
            &q,
        );
        let msg2 = q.lock().unwrap().pop_front().expect("ViewportOpened queued");
        match msg2 {
            AsyncUiUpdate::ViewportOpened {
                seq,
                initializing,
                error,
                pinned_hits,
                ..
            } => {
                assert_eq!(seq, 8);
                assert!(initializing);
                assert!(error.is_none());
                assert_eq!(pinned_hits.len(), 1);
                assert_eq!(pinned_hits[0].name, "系统设置");
            }
            _ => panic!("expected ViewportOpened"),
        }
    }

}
