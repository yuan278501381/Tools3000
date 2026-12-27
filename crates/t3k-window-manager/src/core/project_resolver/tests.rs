use super::*;


    #[test]
    fn decodes_file_uris_with_utf8_chinese_and_unc() {
        assert_eq!(
            decode_file_uri_to_windows_path("file:///c%3A/repo/Tools3000"),
            Some(r"C:\repo\Tools3000".to_string())
        );
        assert_eq!(
            decode_file_uri_to_windows_path(
                "file:///D:/%E9%A1%B9%E7%9B%AE/%E5%B7%A5%E4%BD%9C%E5%8C%BA%20A/"
            ),
            Some(r"D:\项目\工作区 A".to_string())
        );
        assert_eq!(
            decode_file_uri_to_windows_path("file://fileserver/team/share%20docs/"),
            Some(r"\\fileserver\team\share docs".to_string())
        );
        assert_eq!(
            decode_file_uri_to_windows_path("file:///c%3A/"),
            Some(r"C:\".to_string())
        );
        assert_eq!(decode_file_uri_to_windows_path("https://example.com"), None);
    }

    #[test]
    fn resolves_multi_window_vscode_projects_without_cross_matching() {
        let storage_raw = r#"{
            "windowsState": {
                "openedWindows": [
                    { "folder": "file:///c%3A/repo/Tools3000" },
                    { "folder": "file:///c%3A/repo/SBOTerminal" },
                    { "workspace": { "configPath": "file:///d%3A/work/portal.code-workspace" } }
                ],
                "lastActiveWindow": { "folder": "file:///c%3A/repo/Tools3000" }
            },
            "profileAssociations": {
                "workspaces": {
                    "file:///c%3A/repo/LegacyArchive": "__default__profile__",
                    "file:///d%3A/%E6%B5%8B%E8%AF%95%E9%A1%B9%E7%9B%AE": "__default__profile__"
                }
            }
        }"#;
        let root = parse_json(storage_raw).expect("valid storage.json");
        let pool = collect_vscode_storage_candidates(&root);

        assert_eq!(
            match_vscode_project_from_candidates(
                "tools3000_redacted.log - Tools3000 - Visual Studio Code",
                &pool,
                false
            ),
            Some(r"C:\repo\Tools3000".to_string())
        );
        assert_eq!(
            match_vscode_project_from_candidates(
                "● main.ts - SBOTerminal - Visual Studio Code [Administrator]",
                &pool,
                false
            ),
            Some(r"C:\repo\SBOTerminal".to_string())
        );
        assert_eq!(
            match_vscode_project_from_candidates(
                "index.tsx - portal (Workspace) - Cursor",
                &pool,
                false
            ),
            Some(r"D:\work\portal.code-workspace".to_string())
        );
        assert_eq!(
            match_vscode_project_from_candidates(
                "README.md - 测试项目 - Antigravity",
                &pool,
                false
            ),
            Some(r"D:\测试项目".to_string())
        );
    }

    #[test]
    fn parses_jetbrains_recent_projects_and_expands_user_home() {
        let xml = r#"
            <application>
              <component name="RecentProjectsManager">
                <option name="additionalInfo">
                  <map>
                    <entry key="$USER_HOME$/IdeaProjects/order-service" />
                    <entry key="C:/repo/Tools3000" />
                  </map>
                </option>
              </component>
            </application>
        "#;
        let paths = parse_jetbrains_recent_projects_xml(xml, r"C:\Users\alice");
        assert_eq!(
            paths,
            vec![
                r"C:\Users\alice\IdeaProjects\order-service".to_string(),
                r"C:\repo\Tools3000".to_string()
            ]
        );
        assert_eq!(
            match_jetbrains_project_from_candidates(
                "order-service – OrderController.java - IntelliJ IDEA",
                &paths,
                false
            ),
            Some(r"C:\Users\alice\IdeaProjects\order-service".to_string())
        );
    }

    #[test]
    fn builds_clean_launch_commands_for_folder_and_ide_projects() {
        let mut folder_entry = WorkspaceAppEntry {
            entry_kind: "folder".to_string(),
            project_path: r"C:\repo\Tools3000".to_string(),
            exe_path: r"C:\Windows\explorer.exe".to_string(),
            args: String::new(),
            process_name: "explorer.exe".to_string(),
            app_name: "Tools3000".to_string(),
            title_hint: "Tools3000".to_string(),
            aumid: String::new(),
            monitor_id: String::new(),
            monitor_friendly: String::new(),
            monitor_orientation: None,
            monitor_index: None,
            zone_index: None,
            zone_indices: Vec::new(),
            rel_rect: None,
            rect: None,
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };
        let (exe, args) = build_effective_launch_command(&folder_entry);
        assert!(exe.to_ascii_lowercase().ends_with("explorer.exe"));
        assert_eq!(args, r#""C:\repo\Tools3000""#);

        // 根目录 C:\ 不得产生 `"C:\"` 转义陷阱
        folder_entry.project_path = r"C:\".to_string();
        let (_, root_args) = build_effective_launch_command(&folder_entry);
        assert_eq!(root_args, r"C:\");

        // VS Code 具体项目启动命令
        let code_entry = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: r"C:\repo\Tools3000".to_string(),
            exe_path: r"C:\Users\test\AppData\Local\Programs\Microsoft VS Code\Code.exe".to_string(),
            args: String::new(),
            process_name: "Code.exe".to_string(),
            app_name: "Visual Studio Code · Tools3000".to_string(),
            title_hint: "main.rs - Tools3000 - Visual Studio Code".to_string(),
            ..folder_entry
        };
        let (c_exe, c_args) = build_effective_launch_command(&code_entry);
        assert!(c_exe.ends_with("Code.exe"));
        assert_eq!(c_args, r#""C:\repo\Tools3000""#);
        assert!(window_title_matches_project(
            "lib.rs - Tools3000 - Visual Studio Code",
            &code_entry.project_path
        ));
        assert!(!window_title_matches_project(
            "app.ts - SBOTerminal - Visual Studio Code",
            &code_entry.project_path
        ));
    }

    #[test]
    fn real_machine_vscode_or_antigravity_storage_if_present_parses_cleanly() {
        // 实机非破坏性验证：若本机存在 Code 或 Antigravity storage.json，解析绝不失败且产出有效 Windows 路径
        for product in ["Code", "Antigravity"] {
            let pool = read_vscode_storage_candidates_from_appdata(product);
            for (path, prio) in &pool {
                assert!(
                    is_plausible_windows_abs_path(path),
                    "invalid decoded path from {product}: {path}"
                );
                assert!((1..=5).contains(prio));
            }
        }
    }

    fn encode_base64_for_test(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            let b0 = bytes[i] as u32;
            let b1 = if i + 1 < bytes.len() { bytes[i + 1] as u32 } else { 0 };
            let b2 = if i + 2 < bytes.len() { bytes[i + 2] as u32 } else { 0 };
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
            out.push(if i + 1 < bytes.len() {
                TABLE[((triple >> 6) & 0x3F) as usize] as char
            } else {
                '='
            });
            out.push(if i + 2 < bytes.len() {
                TABLE[(triple & 0x3F) as usize] as char
            } else {
                '='
            });
            i += 3;
        }
        out
    }

    fn encode_leb128_for_test(mut v: usize, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    #[test]
    fn decodes_win11_notepad_session_arg_and_tabstate_bin_with_unicode() {
        let sample_path = r"C:\repo\Tools3000\文档\benchmark_records.csv";
        let utf16: Vec<u16> = sample_path.encode_utf16().collect();

        // 1. Win11 Store Notepad /SESSION:<base64> (16B GUID + 0x01 + LEB128 len + UTF-16LE)
        let mut session_raw = vec![0x11u8; 16];
        session_raw.push(0x01);
        encode_leb128_for_test(utf16.len(), &mut session_raw);
        for u in &utf16 {
            session_raw.extend_from_slice(&u.to_le_bytes());
        }
        let cli = format!(r"/SESSION:{}", encode_base64_for_test(&session_raw));
        assert_eq!(decode_notepad_session_arg(&cli), Some(sample_path.to_string()));

        // 2. TabState/*.bin 魔数 4E 50 00 01 + LEB128 len + UTF-16LE
        let mut tab_bin = vec![0x4Eu8, 0x50, 0x00, 0x01];
        encode_leb128_for_test(utf16.len(), &mut tab_bin);
        for u in &utf16 {
            tab_bin.extend_from_slice(&u.to_le_bytes());
        }
        tab_bin.extend_from_slice(&[0x00, 0x01, 0x02, 0x03]);
        assert_eq!(parse_notepad_tabstate_bin(&tab_bin), Some(sample_path.to_string()));

        // 非法魔数必须拒绝
        assert_eq!(parse_notepad_tabstate_bin(&[0x00, 0x00, 0x00, 0x00]), None);
    }

    #[test]
    fn resolves_documents_from_cli_title_recent_and_truncated_ide_titles() {
        // 1. CLI 文档路径提取（过滤 .exe 与噪声标志）
        assert_eq!(
            extract_target_path_from_cli(
                r#"--no-sandbox "C:\repo\Tools3000\.agents\PROJECT_MEMORY.md""#,
                false
            ),
            Some(r"C:\repo\Tools3000\.agents\PROJECT_MEMORY.md".to_string())
        );
        assert_eq!(
            extract_target_path_from_cli(r#""C:\Windows\System32\cmd.exe""#, false),
            None
        );

        // 2. 标题直接嵌绝对路径（如 Notepad++）
        assert_eq!(
            extract_abs_path_from_title(
                r"*C:\repo\Tools3000\README.md - Notepad++",
                false
            ),
            Some(r"C:\repo\Tools3000\README.md".to_string())
        );

        // 3. 通用文档候选匹配：精确匹配 > 隐藏扩展名 stem + 扩展名亲和度，忽略 Untitled/无标题
        let recent = vec![
            RecentDocumentEntry::from_path(r"D:\notes\report.docx".to_string(), false).unwrap(),
            RecentDocumentEntry::from_path(r"D:\notes\report.pdf".to_string(), false).unwrap(),
            RecentDocumentEntry::from_path(r"C:\repo\Tools3000\notes.txt".to_string(), false).unwrap(),
        ];
        assert_eq!(
            match_document_from_candidates("WINWORD.EXE", "report - Word", &[], &recent, false),
            Some(r"D:\notes\report.docx".to_string())
        );
        assert_eq!(
            match_document_from_candidates("notepad.exe", "*notes.txt - 记事本", &[], &recent, false),
            Some(r"C:\repo\Tools3000\notes.txt".to_string())
        );
        assert_eq!(
            match_document_from_candidates("notepad.exe", "无标题 - 记事本", &[], &recent, false),
            None
        );

        // 4. Antigravity 截断尾段 "Tools3000 - Tools3000 - A..."
        let pool = vec![
            (r"C:\repo\Tools3000".to_string(), 3i32),
            (r"C:\repo\OtherApp".to_string(), 2i32),
        ];
        assert_eq!(
            match_vscode_project_from_candidates("Tools3000 - Tools3000 - A...", &pool, false),
            Some(r"C:\repo\Tools3000".to_string())
        );

        // 5. 噪声 CLI 标志清洗
        assert_eq!(
            sanitize_cli_args_for_storage("chrome.exe", "--no-startup-window /prefetch:5"),
            ""
        );
        assert_eq!(
            sanitize_cli_args_for_storage("notepad.exe", "/SESSION:AQIDBA=="),
            ""
        );
    }

    #[test]
    fn self_heals_legacy_store_notepad_workspace_entries_on_launch() {
        let sample_path = r"C:\repo\Tools3000\notes.txt";
        let utf16: Vec<u16> = sample_path.encode_utf16().collect();
        let mut session_raw = vec![0x22u8; 16];
        session_raw.push(0x01);
        encode_leb128_for_test(utf16.len(), &mut session_raw);
        for u in &utf16 {
            session_raw.extend_from_slice(&u.to_le_bytes());
        }

        let legacy_entry = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: String::new(), // 旧工作区尚未保存 project_path
            exe_path: r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2609.11.0_x64__8wekyb3d8bbwe\Notepad\Notepad.exe".to_string(),
            args: format!("/SESSION:{}", encode_base64_for_test(&session_raw)),
            process_name: "Notepad.exe".to_string(),
            app_name: "Notepad".to_string(),
            title_hint: "notes.txt - 记事本".to_string(),
            aumid: String::new(),
            monitor_id: String::new(),
            monitor_friendly: String::new(),
            monitor_orientation: None,
            monitor_index: None,
            zone_index: None,
            zone_indices: Vec::new(),
            rel_rect: None,
            rect: None,
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };

        assert_eq!(effective_entry_project_path(&legacy_entry), sample_path);
        let (exe, args) = build_effective_launch_command(&legacy_entry);
        assert!(
            exe.to_ascii_lowercase().ends_with("notepad.exe")
                && !exe.to_ascii_lowercase().contains("microsoft.windowsnotepad_"),
            "store notepad should normalize away from versioned WindowsApps path, got {exe}"
        );
        assert_eq!(args, format!("\"{sample_path}\""));
        assert!(window_title_matches_project("notes.txt - 记事本", sample_path));
        assert!(window_title_matches_project("notes - 记事本", sample_path));
        assert!(!window_title_matches_project("other.txt - 记事本", sample_path));
    }

    #[test]
    fn chinese_and_multibyte_window_titles_never_panic_on_suffix_stripping() {
        // 精准复现历史上 5 次实机 CrashDump (0xc0000409):
        // 当中文窗口标题字节长度 > 后缀长度 (11/12/13/16 bytes) 且差值落在 3 字节汉字中间时，
        // clean_title_segment 严禁发生 UTF-8 char-boundary panic。
        let adversarial_titles = [
            "点捕获工作区很卡啥情况 - Tools3000 - Antigravity",
            "关于我们与系统设置说明文档 - Visual Studio Code",
            "中文项目名称测试一 - 需求评审纪要 (工作区) - Cursor",
            "中文项目名称测试一二 - 架构方案 (Workspace) - Antigravity",
            "中文项目名称测试一二三 - 管理员权限测试 [管理员] - Code",
            "● 未保存中文设计方案文档 [WSL: Ubuntu] - Tools3000 - Visual Studio Code",
            "日本語ドキュメントと設定画面 - Antigravity",
            "한국어 프로젝트 작업 공간 설정 - Cursor",
            "工作区配置 (只读) • - 记事本",
            "我的报告2026 [兼容模式] - Word",
        ];

        for title in adversarial_titles {
            let vscode_segs = extract_vscode_title_project_candidates(title);
            assert!(!vscode_segs.is_empty(), "expected non-empty segments for '{title}'");
            let _doc = extract_document_title_candidate(title);
            let _matched = window_title_matches_project(title, r"C:\repo\Tools3000");
        }

        // 验证带真实后缀的中文段剥离精确无损
        assert_eq!(clean_title_segment("工具集项目 (工作区)"), "工具集项目");
        assert_eq!(clean_title_segment("工具集项目 (Workspace)"), "工具集项目");
        assert_eq!(clean_title_segment("工具集项目 [管理员]"), "工具集项目");
        assert_eq!(clean_title_segment("工具集项目 [WSL: Ubuntu]"), "工具集项目");

        // 验证 strip_suffix_ascii_ci / strip_prefix_ascii_ci 边界防护
        assert_eq!(strip_suffix_ascii_ci("中文测试长标题字符串", " (Workspace)"), None);
        assert_eq!(strip_suffix_ascii_ci("MyProj (workspace)", " (Workspace)"), Some("MyProj"));
        assert_eq!(strip_prefix_ascii_ci("中文参数", "/session:"), None);
        assert_eq!(strip_prefix_ascii_ci("/SESSION:abc123", "/session:"), Some("abc123"));
    }
