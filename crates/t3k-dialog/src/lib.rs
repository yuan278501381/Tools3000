//! `t3k-dialog` — Tools3000 纯 Rust 2024 文件对话框增强领域引擎。
//!
//! 职责边界：
//! - `policy`：对话框架构/模式分类、排除名单、负坐标多屏与混合 DPI 丝带浮层定位、三明治自动切窗与直接键入策略；
//! - `path_memory`：按应用/按文件类型记忆最近路径、收藏夹与经 `t3k-system::fs_atomic` 的原子落盘；
//! - `tracker`：已打开资源管理器/DOpus/TC 路径聚合去重与 Windows 最近位置解析（100% 强制经 `t3k-system::safe_path`）；
//! - `navigator`：对话框路径跳转协调与标准/非标准（Qt/WPS/JetBrains）策略路由；
//! - `module`：实现 `t3k-extension-sdk::FeatureModule` 并注册全部 15 项 `dialog.*` RPC。

pub mod constants;
pub mod file_manager;
pub mod module;
pub mod navigator;
pub mod non_standard_policy;
pub mod path_memory;
pub mod policy;
pub mod selection_provider;
pub mod tracker;
pub mod win32_backend;
pub mod win32_tracker;
pub mod win32_uia;

pub use file_manager::{
    CoreFileManagerKind, DetectedFileManager, EffectiveFileManagerInfo, FILE_MANAGER_DESCRIPTORS,
    FileManagerAction, FileManagerAdapterRegistry, FileManagerConfig, FileManagerDescriptor,
    FileManagerLaunchPlan, FileManagerLauncher, FileManagerTestResult, ProbeStrategy, SupportTier,
    to_dialog_file_manager_kind,
};
pub use module::{DialogFeatureModule, DirectoryBrowseFn};
pub use navigator::{
    DialogControlSnapshot, DialogNavigationBackend, DialogNavigator, DialogType,
    LocalPolicyNavigationBackend, NavigationPlan, NavigationStrategy, NonStandardDialogInspection,
    apply_search_decision_to_plan, architecture_to_dialog_type,
    extract_local_dir_path_from_non_standard_text, is_installer_process,
    plan_non_standard_navigation, plan_standard_navigation,
};
pub use path_memory::{
    AppMemoryItem, DialogConfigSnapshot, PathMemoryManager, canonical_file_type_key,
    canonical_process_key, directory_for_selection, normalize_path_utf8, sanitize_hotkey_string,
    sanitize_ribbon_position,
};
pub use policy::{
    AutoSwitchDecision, AutoSwitchStateMachine, DialogArchitecture, DialogHostCandidateSignals,
    DialogHostDescriptor, DialogHostKind, DialogMode, DialogModeSignals, DialogStructureSignals,
    DirectTypeContextInfo, DirectTypeHostKind, FileManagerKind, ForegroundWindowRole,
    NonStandardDialogKind, NonStandardEditCandidate, NonStandardEditRole, NonStandardEditSelection,
    NonStandardUiaVerificationSignals, RibbonPlacement, ScreenRect, SearchActionDecision,
    SearchActionKind, can_use_modern_filename_box_fallback, classify_dialog_architecture,
    classify_dialog_host_candidate, classify_dialog_mode, classify_file_manager_window,
    classify_non_standard_dialog_candidate, classify_non_standard_dialog_title_mode,
    compute_breadcrumb_blank_click_x, compute_effective_dialog_dpi_scale,
    compute_safe_ribbon_placement, decide_inline_search_action,
    downgrade_archive_path_to_parent_dir, extract_directory_from_file_manager_text,
    fold_unicode_lower_invariant, is_archive_file_extension, is_custom_extract_path_dialog_process,
    is_focused_control_in_shell_def_view_file_list, is_likely_search_or_filter_edit,
    is_potential_non_standard_dialog_class_fast, is_wps_custom_file_dialog_class,
    is_wps_office_process_name, looks_like_local_or_unc_path_text, normalize_dialog_ui_label,
    resolve_direct_type_starter_char, resolve_quick_jump_directory_candidate,
    select_best_non_standard_edit_candidate, should_process_dialog_win_event,
    should_trigger_direct_type_search, validate_overlay_target_window_class,
    verify_non_standard_dialog_uia_signals,
};
pub use selection_provider::{
    QuickLookAdapterSettings, QuickLookResolveResult, QuickLookResolveStatus,
    QuickLookSelectionProvider,
};
pub use tracker::{
    ExplorerTracker, LnkTargetResolver, OpenExplorerWindow, RecentFolderEntry,
    RecentFolderMenuModel, RecentFolderSource, SafePathProber, ShellLinkIdListSlice,
    SystemRecentSnapshot, SystemSafePathProber, build_recent_menu_model, find_shell_link_id_list,
    folder_key, looks_available_safe, normalize_explorer_folder_path, parent_folder,
    parse_mru_list_ex, same_process_name, split_last_visited_value, valid_id_list_size,
};
pub use win32_backend::Win32DialogNavigationBackend;
pub use win32_tracker::{
    ArkeStateSnapshot, DirectoryOpusSnapshot, SystemRecentFolders, Win32ExplorerTracker,
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus, SafePathProbeResult};

    use super::*;
    use crate::constants::DIALOG_RPC_METHODS;

    struct MockProber {
        cloud_paths: Vec<String>,
        timeout_paths: Vec<String>,
        valid_dirs: Vec<String>,
        valid_files: Vec<String>,
        probe_calls: AtomicUsize,
    }

    impl MockProber {
        fn new() -> Self {
            Self {
                cloud_paths: Vec::new(),
                timeout_paths: Vec::new(),
                valid_dirs: Vec::new(),
                valid_files: Vec::new(),
                probe_calls: AtomicUsize::new(0),
            }
        }
    }

    impl SafePathProber for MockProber {
        fn probe(&self, path: &str, block_cloud_placeholder: bool) -> SafePathProbeResult {
            self.probe_calls.fetch_add(1, Ordering::AcqRel);
            if self
                .cloud_paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case(path))
            {
                return SafePathProbeResult {
                    status: if block_cloud_placeholder {
                        ProbeStatus::CloudPlaceholderBlocked
                    } else {
                        ProbeStatus::Ok
                    },
                    attributes: 0x0040_1000,
                    media_class: PathMediaClass::LocalFixed,
                    resolved_path: path.to_string(),
                    is_directory: false,
                    is_cloud_placeholder: true,
                    from_circuit_breaker: false,
                    used_elevated_unc_fallback: false,
                    win32_error: 0,
                    file_size: 0,
                };
            }
            if self
                .timeout_paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case(path))
            {
                return SafePathProbeResult {
                    status: ProbeStatus::NetworkTimeout,
                    attributes: u32::MAX,
                    media_class: PathMediaClass::NetworkUnc,
                    resolved_path: path.to_string(),
                    is_directory: false,
                    is_cloud_placeholder: false,
                    from_circuit_breaker: false,
                    used_elevated_unc_fallback: false,
                    win32_error: 258,
                    file_size: 0,
                };
            }
            if self
                .valid_dirs
                .iter()
                .any(|p| p.eq_ignore_ascii_case(path))
            {
                return SafePathProbeResult {
                    status: ProbeStatus::Ok,
                    attributes: 0x10,
                    media_class: PathMediaClass::LocalFixed,
                    resolved_path: path.to_string(),
                    is_directory: true,
                    is_cloud_placeholder: false,
                    from_circuit_breaker: false,
                    used_elevated_unc_fallback: false,
                    win32_error: 0,
                    file_size: 0,
                };
            }
            if self
                .valid_files
                .iter()
                .any(|p| p.eq_ignore_ascii_case(path))
            {
                return SafePathProbeResult {
                    status: ProbeStatus::Ok,
                    attributes: 0x20,
                    media_class: PathMediaClass::LocalFixed,
                    resolved_path: path.to_string(),
                    is_directory: false,
                    is_cloud_placeholder: false,
                    from_circuit_breaker: false,
                    used_elevated_unc_fallback: false,
                    win32_error: 0,
                    file_size: 128,
                };
            }
            SafePathProbeResult {
                status: ProbeStatus::NotFound,
                attributes: u32::MAX,
                media_class: PathMediaClass::LocalFixed,
                resolved_path: path.to_string(),
                is_directory: false,
                is_cloud_placeholder: false,
                from_circuit_breaker: false,
                used_elevated_unc_fallback: false,
                win32_error: 2,
                file_size: 0,
            }
        }
    }

    #[test]
    fn ribbon_placement_handles_negative_multimonitor_and_mixed_dpi() {
        // 左侧副屏位于负坐标区间 [-2560, 0]，150% DPI 缩放
        let dlg = ScreenRect::new(-1800, 120, -900, 820);
        let work = ScreenRect::new(-2560, 0, 0, 1400);
        let scale = compute_effective_dialog_dpi_scale(1.0, 1.5);
        assert!((scale - 1.5).abs() < 1e-4);

        let top_right = compute_safe_ribbon_placement(dlg, work, scale, 220, 36, "top-right");
        assert!(top_right.fits);
        assert!(top_right.x >= dlg.left + (112.0 * 1.5) as i32);
        assert!(top_right.x + 220 <= dlg.right - (145.0 * 1.5) as i32);
        assert_eq!(top_right.y, 125);

        // 对话框紧贴工作区底边时，底部丝带优雅内收至对话框底边内侧
        let low_dlg = ScreenRect::new(-1800, 720, -900, 1395);
        let bottom = compute_safe_ribbon_placement(low_dlg, work, scale, 220, 40, "bottom-center");
        assert!(bottom.fits);
        assert!(bottom.y + 40 <= work.bottom);
        assert!(bottom.y < low_dlg.bottom);
    }

    #[test]
    fn direct_type_defaults_off_and_protects_edit_and_quicklook_space() {
        let cfg = DialogConfigSnapshot::default();
        assert!(!cfg.direct_type_in_dialog);
        assert!(!cfg.direct_type_in_explorer);

        let ctx = DirectTypeContextInfo {
            host_kind: DirectTypeHostKind::FileDialog,
            is_text_input_control: false,
            is_file_list_control: true,
            has_ctrl_or_alt_or_win: false,
            shift_pressed: false,
            is_ime_composing: false,
            is_popup_menu_or_modal_open: false,
        };
        assert!(!should_trigger_direct_type_search(b'A' as u32, &ctx, false));
        assert!(should_trigger_direct_type_search(b'A' as u32, &ctx, true));
        // 空格保护 QuickLook
        assert!(!should_trigger_direct_type_search(0x20, &ctx, true));
        // 焦点位于地址栏/Edit 时绝不拦截
        assert!(!is_focused_control_in_shell_def_view_file_list(
            "Edit",
            &["SHELLDLL_DefView"],
            false,
            false
        ));
        assert!(is_focused_control_in_shell_def_view_file_list(
            "DirectUIHWND",
            &["SHELLDLL_DefView"],
            false,
            false
        ));
    }

    #[test]
    fn tracker_enforces_safe_path_and_skips_cloud_placeholders_and_offline_smb() {
        let mut mock = MockProber::new();
        mock.valid_dirs.push(r"D:\Workspace".to_string());
        mock.valid_dirs.push(r"C:\Tools".to_string());
        mock.cloud_paths.push(r"C:\OneDrive\CloudOnly.zip".to_string());
        mock.timeout_paths.push(r"\\192.168.1.99\nas\Offline".to_string());
        let prober = Arc::new(mock);

        let tracker = ExplorerTracker::with_prober(prober.clone());
        tracker.notify_file_manager_activated(200);
        let open = tracker.update_open_windows(&[
            (100, FileManagerKind::WindowsExplorer, "file:///D:/Workspace".to_string()),
            (200, FileManagerKind::TotalCommander, r"C:\Tools\*.*".to_string()),
            (300, FileManagerKind::DirectoryOpus, r"C:\OneDrive\CloudOnly.zip".to_string()),
            (400, FileManagerKind::WindowsExplorer, r"\\192.168.1.99\nas\Offline".to_string()),
            (500, FileManagerKind::DirectoryOpus, r"d:\workspace\".to_string()),
        ]);

        // LRU 窗口 200 优先，大小写重复项自动去重，云占位符与离线 SMB 全部安全拦截跳过
        assert_eq!(open, vec![r"C:\Tools".to_string(), r"D:\Workspace".to_string()]);
        assert_eq!(tracker.get_active_explorer_path().as_deref(), Some(r"C:\Tools"));
        assert!(prober.probe_calls.load(Ordering::Acquire) >= 4);
    }

    #[test]
    fn path_memory_atomic_persistence_and_file_type_memory_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_dialog_mem_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("dialog_memory.json");

        let mgr = PathMemoryManager::with_storage_path(file.clone());
        mgr.record_app_path("Code.exe", r"D:/Projects/Tools3000/");
        mgr.record_file_type_path(".PNG", r"D:/Screenshots/");
        mgr.add_favorite(r"D:\Projects\Tools3000");
        mgr.set_app_fixed_workspace("Code.exe", r"D:\FixedRoot", true);

        let reloaded = PathMemoryManager::with_storage_path(file);
        assert_eq!(
            reloaded.get_effective_app_path("CODE.EXE").as_deref(),
            Some(r"D:\FixedRoot")
        );
        assert_eq!(
            reloaded.get_file_type_path("png").as_deref(),
            Some(r"D:\Screenshots")
        );
        assert_eq!(reloaded.get_favorites(), vec![r"D:\Projects\Tools3000".to_string()]);
        assert!(!reloaded.config_snapshot().direct_type_in_dialog);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dialog_navigator_routes_standard_and_non_standard_safely() {
        let mut mock = MockProber::new();
        mock.valid_dirs.push(r"D:\Docs".to_string());
        mock.cloud_paths.push(r"C:\OneDrive\Placeholder".to_string());
        let nav = DialogNavigator::with_deps(
            Arc::new(mock),
            Arc::new(LocalPolicyNavigationBackend),
        );

        let modern_save = DialogControlSnapshot {
            dialog_hwnd: 0x1001,
            architecture: DialogArchitecture::ModernIFileDialog,
            mode: DialogMode::SaveFile,
            has_address_toolbar: true,
            ..DialogControlSnapshot::default()
        };
        let plan = nav
            .navigate_search_result(&modern_save, r"D:\Docs\report.docx", false, false, true)
            .expect("SaveFile should navigate folder only");
        assert_eq!(plan.strategy, NavigationStrategy::ModernAddressBar);
        assert_eq!(plan.target_folder, r"D:\Docs");
        // SaveFile 铁壁保护：即便 Shift+Enter 绝不改写文件名也绝不提交！
        assert!(plan.fill_file_name.is_none());
        assert!(!plan.confirm_open);

        // 云占位目标目录必须被 SafePath 拒绝
        assert!(nav.navigate_standard(&modern_save, r"C:\OneDrive\Placeholder").is_err());

        // WPS 折叠面包屑非标窗路由
        let wps_insp = NonStandardDialogInspection {
            kind: NonStandardDialogKind::QtFileDialog,
            verified: true,
            is_wps_office: true,
            has_file_list_or_tree: true,
            has_button: true,
            has_breadcrumb_address_container: true,
            ..NonStandardDialogInspection::default()
        };
        let wps_plan = nav
            .navigate_non_standard(0x2002, &wps_insp, r"D:\Docs")
            .expect("WPS breadcrumb plan should succeed");
        assert_eq!(wps_plan.strategy, NavigationStrategy::NonStandardUiaAddressBar);
        assert!(wps_plan.activate_wps_breadcrumb_first);
    }

    #[test]
    fn feature_module_registers_all_15_rpc_methods_with_lazy_activation() {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Box::new(DialogFeatureModule::new()))
            .expect("dialog module registration must succeed");

        let methods = registry.router().methods();
        assert_eq!(methods.len(), 15);
        for expected in DIALOG_RPC_METHODS {
            assert!(
                methods.contains(&expected),
                "missing expected dialog RPC: {expected}"
            );
        }

        let resp = registry.dispatch_rpc(&RpcRequest {
            method: "dialog.getConfig".to_string(),
            trace_id: "dlg-trace-1".to_string(),
            payload: json!({}),
        });
        assert!(resp.ok);
        assert_eq!(resp.trace_id, "dlg-trace-1");
        assert_eq!(resp.data.unwrap()["directTypeInDialog"], json!(false));
    }

    #[test]
    fn system_recent_parsers_reject_malformed_and_merge_round_robin() {
        // MRUListEx 带重复与 0xFFFFFFFF 终止符
        let mru_bytes = [
            2u32.to_le_bytes(),
            0u32.to_le_bytes(),
            2u32.to_le_bytes(),
            u32::MAX.to_le_bytes(),
            9u32.to_le_bytes(),
        ]
        .concat();
        assert_eq!(parse_mru_list_ex(&mru_bytes), vec![2, 0]);
        // 截断的 ITEMIDLIST 必须返回 0
        assert_eq!(valid_id_list_size(&[0x10, 0x00, 0x01]), 0);
        assert_eq!(valid_id_list_size(&[0x04, 0x00, 0xAA, 0xBB, 0x00, 0x00]), 6);

        let snap = SystemRecentSnapshot {
            app_last_visited: vec![
                RecentFolderEntry {
                    path: r"D:\WordDocs".to_string(),
                    process_name: "WINWORD.EXE".to_string(),
                    source: RecentFolderSource::AppLastVisited,
                },
                RecentFolderEntry {
                    path: r"D:\OtherApp".to_string(),
                    process_name: "notepad.exe".to_string(),
                    source: RecentFolderSource::AppLastVisited,
                },
            ],
            saved_or_opened: vec![RecentFolderEntry {
                path: r"D:\Saved".to_string(),
                process_name: String::new(),
                source: RecentFolderSource::SavedOrOpenedFile,
            }],
            recent_items: vec![RecentFolderEntry {
                path: r"D:\RecentItem".to_string(),
                process_name: String::new(),
                source: RecentFolderSource::RecentItems,
            }],
        };
        let model = build_recent_menu_model(
            "winword.exe",
            r"D:\WordDocs\",
            &[r"D:\History1".to_string()],
            &snap,
            10,
        );
        // D:\WordDocs 与 D:\WordDocs\ 去重后仅在 this_app 保留 1 条
        assert_eq!(model.this_app.len(), 1);
        assert_eq!(model.recent.len(), 4);
    }

    #[test]
    fn non_standard_edit_selector_excludes_search_box_issue_66() {
        let cands = vec![
            NonStandardEditCandidate {
                index: 0,
                name: "搜索文件".to_string(),
                rel_center_x: 0.80,
                rel_center_y: 0.12,
                rel_width: 0.25,
                ..NonStandardEditCandidate::default()
            },
            NonStandardEditCandidate {
                index: 1,
                name: "文件名".to_string(),
                current_value: "report.docx".to_string(),
                rel_center_x: 0.45,
                rel_center_y: 0.85,
                rel_width: 0.55,
                ..NonStandardEditCandidate::default()
            },
        ];
        let picked = select_best_non_standard_edit_candidate(
            NonStandardDialogKind::QtFileDialog,
            &cands,
        );
        assert_eq!(picked.index, 1);
        assert_eq!(picked.role, NonStandardEditRole::FileNameEdit);
    }

    #[test]
    fn auto_switch_sandwich_and_hard_blocked_hotkey_rejection() {
        let mut sm = AutoSwitchStateMachine::new();
        // 对话框 D -> 文件管理器 M -> 回到对话框 D（三明治序列触发同步）
        assert!(!sm.on_foreground_changed(100, ForegroundWindowRole::TrackedDialog, 1000, false).should_sync);
        assert!(!sm.on_foreground_changed(200, ForegroundWindowRole::SupportedFileManager, 1500, false).should_sync);
        let dec = sm.on_foreground_changed(100, ForegroundWindowRole::TrackedDialog, 2000, false);
        assert!(dec.should_sync);
        assert_eq!(dec.target_dialog, 100);
        assert_eq!(dec.source_file_manager, 200);

        // 中途切到无关窗口立即中断重置
        sm.on_foreground_changed(100, ForegroundWindowRole::TrackedDialog, 3000, false);
        sm.on_foreground_changed(200, ForegroundWindowRole::SupportedFileManager, 3200, false);
        sm.on_foreground_changed(300, ForegroundWindowRole::Other, 3300, false);
        assert!(!sm.on_foreground_changed(100, ForegroundWindowRole::TrackedDialog, 3400, false).should_sync);

        // HardBlocked 系统保留热键（Alt+F4 / Win+L）必须被 dialog.updateConfig 拦截
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(DialogFeatureModule::new())).unwrap();
        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "dialog.updateConfig".to_string(),
            trace_id: "d-hk-block".to_string(),
            payload: json!({ "quickJumpHotkey": "Alt+F4" }),
        });
        assert!(resp.ok);
        let body = resp.data.unwrap();
        assert_eq!(body["success"], json!(false));
        assert_eq!(body["error"], json!("system_reserved_hotkey"));
    }

    #[test]
    fn wps_archive_downgrade_and_file_manager_text_extraction() {
        assert_eq!(
            downgrade_archive_path_to_parent_dir(r"D:\Downloads\bundle.zip"),
            r"D:\Downloads"
        );
        assert_eq!(
            extract_directory_from_file_manager_text(
                FileManagerKind::TotalCommander,
                r"D:\Workspace\Tools3000\*.*>"
            ),
            r"D:\Workspace\Tools3000"
        );
        assert_eq!(
            extract_directory_from_file_manager_text(
                FileManagerKind::WinRar,
                r"D:\Archives\demo.7z - WinRAR"
            ),
            r"D:\Archives"
        );
    }
}
