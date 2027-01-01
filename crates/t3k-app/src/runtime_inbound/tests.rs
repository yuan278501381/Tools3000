    use super::*;

    #[test]
    fn clipboard_hover_relative_image_file_resolves_to_absolute_image_path() {
        let dir = std::env::temp_dir().join(format!("t3k_hover_blob_{}", std::process::id()));
        let blobs = dir.join("blobs");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&blobs).unwrap();
        let file = blobs.join("shot_hover.png");
        std::fs::write(&file, b"PNG_DATA").unwrap();

        let item = json!({
            "id": 1,
            "kind": "image",
            "imageFile": "shot_hover.png"
        });
        let hydrated = clipboard_toggle::hydrate_clipboard_hover_item_paths(item, &blobs);
        let resolved = hydrated["imagePath"].as_str().expect("imagePath injected");
        let p = std::path::Path::new(resolved);
        assert!(p.is_absolute(), "imagePath must be absolute: {resolved}");
        assert!(p.exists(), "resolved imagePath must exist: {resolved}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_hotkey_requires_foreground_distinguishes_modal_and_passive_actions() {
        for modal_hotkey in [
            "Screenshot",
            "Repeat Last Capture",
            "Delayed Capture",
            "Quick Fullscreen Capture",
            "Quick Window Capture",
            "OCR",
            "Record",
            "Quick Fullscreen Record",
            "Screen Annotator",
            "Toggle Screen Annotator",
            "Annotator Toggle",
            "Toggle Spotlight",
            "Spotlight Toggle",
            "Capture Scroll",
            "Quick Switch",
            "Snap Zones Toggle",
            "Layout Hub",
            "Workspace Hub",
            "Window Pick",
        ] {
            assert!(
                overlay_hotkey_requires_foreground(modal_hotkey),
                "{modal_hotkey} must require foreground"
            );
        }

        for passive_hotkey in [
            "Toggle Keycast",
            "Keycast Toggle",
            "Pin Paste",
            "Pin From Clipboard",
            "Paste Queue Next",
            "Toggle Paste Queue Recording",
            "Pin Toggle All",
            "Always On Top Toggle",
        ] {
            assert!(
                !overlay_hotkey_requires_foreground(passive_hotkey),
                "{passive_hotkey} must preserve focus"
            );
        }
    }

    #[test]
    fn modal_overlay_hotkeys_grant_foreground_and_passive_preserve_focus() {
        use std::path::PathBuf;
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicU32, Ordering};
        use t3k_isolation::RuntimeNamespace;
        use crate::managed_registry::{
            ManagedChildRegistry, ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };

        struct FakeOverlayBackend {
            next_pid: AtomicU32,
            spawns: Mutex<Vec<ManagedSpawnRequest>>,
            grants: Mutex<Vec<u32>>,
        }

        impl ManagedProcessBackend for FakeOverlayBackend {
            fn is_current_process_elevated(&self) -> bool {
                false
            }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, Ordering::Relaxed);
                self.spawns.lock().unwrap().push(req.clone());
                if req.grant_foreground_to_child {
                    self.grants.lock().unwrap().push(pid);
                }
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: false,
                    bound_to_job_object: false,
                    foreground_granted: req.grant_foreground_to_child,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool {
                true
            }
            fn terminate_pid(&self, _pid: u32) -> bool {
                true
            }
            fn allow_set_foreground(&self, pid: u32) -> bool {
                self.grants.lock().unwrap().push(pid);
                true
            }
        }

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let backend = Arc::new(FakeOverlayBackend {
            next_pid: AtomicU32::new(7000),
            spawns: Mutex::new(Vec::new()),
            grants: Mutex::new(Vec::new()),
        });
        let reg = ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend.clone(),
        );

        // 1. 被动热键冷启 OverlayHost 严禁抢焦
        assert!(!prepare_overlay_hotkey_resident(&reg, None, "Pin Toggle All", 100));
        assert!(backend.grants.lock().unwrap().is_empty());
        assert!(!backend.spawns.lock().unwrap()[0].grant_foreground_to_child);

        // 2. Screen Annotator / Toggle Screen Annotator / Toggle Spotlight 必须授予 AllowSetForegroundWindow
        for hk in ["Screen Annotator", "Toggle Screen Annotator", "Toggle Spotlight"] {
            let before = backend.grants.lock().unwrap().len();
            assert!(prepare_overlay_hotkey_resident(&reg, None, hk, 200));
            assert!(
                backend.grants.lock().unwrap().len() > before,
                "{hk} must grant AllowSetForegroundWindow to OverlayHost"
            );
        }

        // 3. 模态热键冷启路径同样在 spawn 期就标记 grant_foreground_to_child=true
        let cold_backend = Arc::new(FakeOverlayBackend {
            next_pid: AtomicU32::new(8000),
            spawns: Mutex::new(Vec::new()),
            grants: Mutex::new(Vec::new()),
        });
        let cold_reg = ManagedChildRegistry::with_backend(
            RuntimeNamespace::from_lookup(|_| None),
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            cold_backend.clone(),
        );
        assert!(prepare_overlay_hotkey_resident(&cold_reg, None, "Toggle Screen Annotator", 300));
        assert!(cold_backend.spawns.lock().unwrap()[0].grant_foreground_to_child);
        assert!(cold_backend.grants.lock().unwrap().contains(&8000));
    }

    #[test]
    fn clipboard_image_copied_without_valid_path_never_suppresses_clipboard_update() {
        use t3k_clipboard::DebounceDecision;
        use crate::settings_compat_rpc::tests::make_test_root;

        let root = make_test_root("CaptureBypassGuard");
        let coord = root.coordinator();

        // 1. 载荷无 path（或仅含宽高与 sequenceNumber）时绝不得登记 bypass，放行后续 WM_CLIPBOARDUPDATE 自然入库
        let no_path_env = HostEnvelope::event(
            "capture",
            "clipboardImageCopied",
            json!({ "width": 320, "height": 200, "sequenceNumber": 77101 }),
        );
        handle_resident_inbound(&coord, ResidentRole::OverlayHost, &no_path_env);
        assert_eq!(
            coord.clipboard_mgr().evaluate_clipboard_update(77101, 10_000),
            DebounceDecision::Accept,
            "missing path must never suppress subsequent WM_CLIPBOARDUPDATE"
        );

        // 2. 载荷指向不存在文件或非法伪 PNG 时同样绝不得登记 bypass
        let tmp_dir = std::env::temp_dir().join(format!("t3k_clip_bypass_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let bad_png = tmp_dir.join("corrupt.png");
        std::fs::write(&bad_png, b"NOT_A_VALID_PNG_PAYLOAD_1234567890").unwrap();
        let bad_env = HostEnvelope::event(
            "capture",
            "clipboardImageCopied",
            json!({ "path": bad_png.display().to_string(), "sequenceNumber": 77102 }),
        );
        handle_resident_inbound(&coord, ResidentRole::OverlayHost, &bad_env);
        assert_eq!(
            coord.clipboard_mgr().evaluate_clipboard_update(77102, 20_000),
            DebounceDecision::Accept,
            "corrupt/unreadable PNG path must never suppress subsequent WM_CLIPBOARDUPDATE"
        );

        // 3. 载荷为真实合法 PNG 文件时：直通入库成功，并对同 sequenceNumber 登记防重抑制
        let good_png = tmp_dir.join("valid_1x1.png");
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[255u8; 16]).unwrap();
        }
        std::fs::write(&good_png, &png_bytes).unwrap();
        let good_env = HostEnvelope::event(
            "capture",
            "clipboardImageCopied",
            json!({
                "path": good_png.display().to_string(),
                "sourceApp": "Tools3000.exe",
                "sequenceNumber": 77103
            }),
        );
        handle_resident_inbound(&coord, ResidentRole::OverlayHost, &good_env);
        assert_eq!(
            coord.clipboard_mgr().evaluate_clipboard_update(77103, 30_000),
            DebounceDecision::SuppressedInternal,
            "valid PNG direct ingest must suppress duplicate WM_CLIPBOARDUPDATE for same sequence"
        );
        let q = coord
            .clipboard_mgr()
            .query_items_json("", "", "", 10, 0, false);
        let items = q["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["kind"], json!("image"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    fn make_solid_png_2x2(r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut png_bytes = Vec::new();
        let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let px = [r, g, b, 255u8];
        let mut data = Vec::with_capacity(16);
        for _ in 0..4 {
            data.extend_from_slice(&px);
        }
        writer.write_image_data(&data).unwrap();
        drop(writer);
        png_bytes
    }

    #[test]
    fn reannotated_image_replace_base_and_sidecar_probe_e2e_no_duplicates() {
        use crate::clipboard_ui_bridge::sidecar_probe;
        use crate::rpc_domains::capture_rpc::normalize_edit_image_with_sidecar_payload;
        use crate::settings_compat_rpc::tests::make_test_root;

        let root = make_test_root("ReeditReplaceBaseE2E");
        let coord = root.coordinator();

        // 1. 验证 P1 与 P3 Sidecar 规范目录路径 100% 一致 (`<data_dir>/capture_sidecars`)
        let canonical_sidecar_dir = sidecar_probe::resolve_canonical_sidecar_dir(coord.data_dir());
        assert_eq!(
            canonical_sidecar_dir,
            coord
                .data_dir()
                .join(t3k_capture_markup::constants::SIDECAR_SUBDIR_NAME)
        );

        // 2. 原始外部截图入库（无 sourceGroupKey），附带备注
        let png_base = make_solid_png_2x2(10, 20, 30);
        let orig_id = coord
            .clipboard_mgr()
            .ingest_image_png(&png_base, 2, 2, "chrome.exe", "", None);
        assert!(orig_id > 0);
        assert!(coord.clipboard_mgr().set_item_note(orig_id, "待重标注截图"));

        let orig_item = coord.clipboard_mgr().get_item_json(orig_id).unwrap();
        assert!(!sidecar_probe::sidecar_exists_for_image_item(&coord, &orig_item));

        // 3. 开启 replace_base 策略并校验 P1 -> P3 editImageWithSidecar 载荷规范（standalone=true 且绝无 pinId）
        let _ = coord
            .config_store()
            .set_value("/capture/reannotateClipboardPolicy", json!("replace_base"));
        assert_eq!(
            coord.clipboard_mgr().get_settings().same_base_image_policy,
            t3k_clipboard::SameBaseImagePolicy::ReplaceBase
        );
        let reedit_req = sidecar_probe::build_clipboard_reedit_payload(&coord, orig_id, &orig_item)
            .expect("reedit payload");
        assert_eq!(reedit_req["standalone"], json!(true));
        assert!(reedit_req.get("pinId").is_none());
        assert_eq!(reedit_req["sourceClipboardId"], json!(orig_id));
        assert_eq!(reedit_req["replaceSameBase"], json!(true));
        assert_eq!(
            reedit_req["sidecarDir"],
            json!(canonical_sidecar_dir.display().to_string())
        );

        // 同时验证 capture_rpc 入口在 pinId 缺失或为 0 时剔除 pinId 并补 standalone=true；非零 pinId 保留
        let norm_standalone = normalize_edit_image_with_sidecar_payload(
            coord.data_dir(),
            coord.config_store(),
            &json!({ "imagePath": reedit_req["imagePath"], "pinId": 0 }),
        );
        assert!(norm_standalone.get("pinId").is_none());
        assert_eq!(norm_standalone["standalone"], json!(true));
        assert_eq!(norm_standalone["replaceSameBase"], json!(true));
        assert_eq!(
            norm_standalone["sidecarDir"],
            json!(canonical_sidecar_dir.display().to_string())
        );
        let norm_pin = normalize_edit_image_with_sidecar_payload(
            coord.data_dir(),
            coord.config_store(),
            &json!({ "pinId": 88 }),
        );
        assert_eq!(norm_pin["pinId"], json!(88));
        assert!(norm_pin.get("standalone").is_none());

        // 4. 模拟 P3 落盘 Sidecar（v1 标注图 + clean_base）并发回 capture.reannotatedImage（pngBase64）
        let png_v1 = make_solid_png_2x2(200, 30, 40);
        let bgra_base = t3k_capture_markup::sidecar::decode_png_bytes_to_bgra(&png_base).unwrap();
        let bgra_v1 = t3k_capture_markup::sidecar::decode_png_bytes_to_bgra(&png_v1).unwrap();
        let store = t3k_capture_markup::MarkupSidecarStore::new(
            canonical_sidecar_dir.clone(),
            Arc::clone(coord.config_store()),
        );
        let elem = t3k_capture_markup::MarkupElement {
            tool: t3k_capture_markup::MarkupTool::Arrow,
            ..Default::default()
        };
        let saved_v1 = store
            .save_sidecar(&bgra_v1, &bgra_base, std::slice::from_ref(&elem))
            .unwrap();
        assert!(saved_v1.saved);

        let v1_b64 = crate::input_exec::encode_base64_bytes(&png_v1);
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "capture",
                "reannotatedImage",
                json!({
                    "pngBase64": v1_b64,
                    "baseGroupKey": saved_v1.base_hash,
                    "sourceClipboardId": orig_id,
                    "replaceSameBase": true,
                    "sidecarDir": canonical_sidecar_dir.display().to_string(),
                    "hasSidecar": true,
                    "width": 2,
                    "height": 2,
                    "skipClipboardBypass": true,
                }),
            ),
        );

        let mut snap1 = coord
            .clipboard_mgr()
            .query_items_json("", "image", "", 20, 0, false);
        sidecar_probe::hydrate_snapshot_sidecar_flags(&coord, &mut snap1);
        assert_eq!(snap1["total"], json!(1), "replace_base must not leave duplicate items");
        let id_v1 = snap1["items"][0]["id"].as_u64().unwrap();
        assert_eq!(snap1["items"][0]["note"], json!("待重标注截图"));
        assert_eq!(snap1["items"][0]["hasSidecar"], json!(true));

        // 验证 capture.hasImageSidecar RPC 对真实剪贴板 blob 路径命中 true
        let v1_blob_path = crate::clipboard_win32::resolve_blob_path(
            &coord.clipboard_mgr().blobs_dir(),
            snap1["items"][0]["imageFile"].as_str().unwrap(),
        );
        let rpc_has = root.bridge().dispatch_sync(RpcRequest {
            method: "capture.hasImageSidecar".to_string(),
            trace_id: "t-has-sc".to_string(),
            payload: json!({ "path": v1_blob_path.display().to_string() }),
        });
        assert!(rpc_has.ok);
        assert_eq!(rpc_has.data.unwrap()["hasSidecar"], json!(true));

        // 5. 同底图二次重标注（不传 sourceClipboardId，仅凭 baseGroupKey 原地复用同一 ID 替换）
        let png_v2 = make_solid_png_2x2(40, 210, 80);
        let bgra_v2 = t3k_capture_markup::sidecar::decode_png_bytes_to_bgra(&png_v2).unwrap();
        let saved_v2 = store.save_sidecar(&bgra_v2, &bgra_base, &[elem]).unwrap();
        assert!(saved_v2.saved);
        assert_eq!(saved_v2.base_hash, saved_v1.base_hash);

        let tmp_v2 = coord.data_dir().join("reannotated_v2.png");
        std::fs::write(&tmp_v2, &png_v2).unwrap();
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "capture",
                "reannotatedImage",
                json!({
                    "imagePath": tmp_v2.display().to_string(),
                    "baseGroupKey": saved_v2.base_hash,
                    "replaceSameBase": true,
                    "skipClipboardBypass": true,
                }),
            ),
        );
        let mut snap2 = coord
            .clipboard_mgr()
            .query_items_json("", "image", "", 20, 0, false);
        sidecar_probe::hydrate_snapshot_sidecar_flags(&coord, &mut snap2);
        assert_eq!(snap2["total"], json!(1));
        assert_eq!(snap2["items"][0]["id"], json!(id_v1));
        assert_eq!(snap2["items"][0]["hasSidecar"], json!(true));

        // 6. append 模式正常新增一条
        let png_v3 = make_solid_png_2x2(90, 90, 220);
        let v3_b64 = crate::input_exec::encode_base64_bytes(&png_v3);
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "capture",
                "reannotatedImage",
                json!({
                    "pngBase64": v3_b64,
                    "baseGroupKey": saved_v2.base_hash,
                    "replaceSameBase": false,
                    "skipClipboardBypass": true,
                }),
            ),
        );
        let snap3 = coord
            .clipboard_mgr()
            .query_items_json("", "image", "", 20, 0, false);
        assert_eq!(snap3["total"], json!(2));
    }

    #[test]
    fn toolbar_config_sync_migrates_legacy_shape_and_routes_settings_navigate() {
        use crate::settings_compat_rpc::tests::make_test_root;

        // 1. 历史 "shape" 兼容展开：顺序展开为 3 项 (rect/ellipse/line)，隐藏展开为 4 项 (+spotlight)
        let norm_order = capture_sync::normalize_capture_toolbar_order(&[
            "shape".to_string(),
            "arrow".to_string(),
            "customize".to_string(),
            "rect".to_string(),
        ]);
        assert_eq!(&norm_order[0..4], &["rect", "ellipse", "line", "arrow"]);
        assert_eq!(norm_order.len(), capture_sync::DEFAULT_CAPTURE_TOOLBAR_ORDER.len());
        assert!(!norm_order.iter().any(|s| s == "shape" || s == "customize"));

        let norm_hidden = capture_sync::normalize_capture_toolbar_hidden(&[
            "shape".to_string(),
            "watermark".to_string(),
            "confirm".to_string(),
        ]);
        assert_eq!(
            norm_hidden,
            vec!["rect", "ellipse", "line", "spotlight", "watermark"]
        );

        // 2. 配置键监听白名单覆盖全部要求前缀与键
        for key in [
            "/capture/toolbarOrder",
            "/capture/toolbarHidden",
            "/capture/markup/strokeColor",
            "/capture/beautyShell/enabled",
            "/capture/showCrosshair",
            "/capture/copyColorAutoExit",
            "/capture/actionShortcuts/copy",
            "/capture/keys/rect",
            "/capture/reannotateClipboardPolicy",
        ] {
            assert!(
                capture_sync::is_capture_toolbar_sync_config_key(key),
                "config key {key} must trigger toolbarConfigChanged broadcast"
            );
        }

        // 3. ConfigStore 写入旧 "shape" 与各项截图设置 -> payload 自动迁移并全量打包
        let root = make_test_root("ToolbarConfigSync");
        let coord = root.coordinator();
        let cfg = coord.config_store();
        let _ = cfg.set_value("/capture/toolbarOrder", json!(["shape", "pen"]));
        let _ = cfg.set_value("/capture/toolbarHidden", json!(["shape"]));
        let _ = cfg.set_value("/capture/showCrosshair", json!(true));
        let _ = cfg.set_value("/capture/copyColorAutoExit", json!(false));
        let _ = cfg.set_value("/capture/markup/strokeWidth", json!(6));
        let _ = cfg.set_value("/capture/beautyShell/enabled", json!(true));
        let _ = cfg.set_value("/capture/actionShortcuts/save", json!("Ctrl+S"));

        let payload =
            capture_sync::build_capture_toolbar_config_payload(cfg, Some("/capture/toolbarOrder"));
        assert_eq!(payload["showCrosshair"], json!(true));
        assert_eq!(payload["copyColorAutoExit"], json!(false));
        assert_eq!(payload["markup"]["strokeWidth"], json!(6));
        assert_eq!(payload["beautyShell"]["enabled"], json!(true));
        assert_eq!(payload["actionShortcuts"]["save"], json!("Ctrl+S"));
        let order_arr: Vec<&str> = payload["toolbarOrder"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(&order_arr[0..4], &["rect", "ellipse", "line", "pen"]);
        let hidden_arr: Vec<&str> = payload["toolbarHidden"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(hidden_arr, vec!["rect", "ellipse", "line", "spotlight"]);
        // 已自动回写迁移结果至 ConfigStore
        assert_eq!(
            cfg.get_value("/capture/toolbarHidden"),
            Some(json!(["rect", "ellipse", "line", "spotlight"]))
        );

        // 4. P3 上行 capture.toolbarConfigChanged 消费并持久化写回 P1 ConfigStore
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "capture",
                "toolbarConfigChanged",
                json!({
                    "toolbarOrder": ["arrow", "shape"],
                    "toolbarHidden": ["watermark", "shape"],
                    "showCrosshair": false,
                }),
            ),
        );
        let persisted_order: Vec<String> = cfg
            .get_value("/capture/toolbarOrder")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        assert_eq!(&persisted_order[0..4], &["arrow", "rect", "ellipse", "line"]);
        assert_eq!(
            cfg.get_value("/capture/toolbarHidden"),
            Some(json!(["watermark", "rect", "ellipse", "line", "spotlight"]))
        );
        assert_eq!(cfg.get_value("/capture/showCrosshair"), Some(json!(false)));

        // 5. P3 触发「编辑快捷键」/ settings.navigate 正确构造 page + subTab
        let nav1 = capture_sync::build_settings_navigate_payload(
            "settings",
            "navigate",
            &json!({ "page": "capture", "subTab": "shortcuts" }),
        );
        assert_eq!(nav1, json!({ "page": "capture", "subTab": "shortcuts" }));

        let nav2 = capture_sync::build_settings_navigate_payload(
            "capture",
            "editShortcuts",
            &json!({}),
        );
        assert_eq!(nav2, json!({ "page": "capture", "subTab": "shortcuts" }));

        let nav3 = capture_sync::build_settings_navigate_payload(
            "overlay",
            "openSettings",
            &json!({ "navId": "capture", "subTab": "toolbar_customizer" }),
        );
        assert_eq!(
            nav3,
            json!({ "page": "capture", "subTab": "toolbar_customizer" })
        );
    }

    #[test]
    fn recording_start_overlay_and_toggle_rpcs_forward_to_overlay_and_respect_feature_flag() {
        use crate::settings_compat_rpc::tests::make_test_root;

        let root = make_test_root("RecStartOverlayRpc");
        let cfg = root.config();
        let br = root.bridge();

        // 1. GPUI 调用 recording.startOverlay (scope="window") -> 更新模块状态并转发至 OverlayHost
        let r1 = br.dispatch_sync(RpcRequest {
            method: "recording.startOverlay".to_string(),
            trace_id: "t-rec-ov-1".to_string(),
            payload: json!({ "scope": "window" }),
        });
        assert!(r1.ok);
        let d1 = r1.data.unwrap();
        assert_eq!(d1["success"], json!(true));
        assert_eq!(d1["scope"], json!("window"));
        assert_eq!(d1["mode"], json!("window"));
        assert_eq!(d1["overlay"]["role"], json!("overlay"));
        assert_eq!(d1["overlay"]["method"], json!("recording.startOverlay"));

        let st = br.dispatch_sync(RpcRequest {
            method: "captureRecord.getStatus".to_string(),
            trace_id: "t-rec-st".to_string(),
            payload: json!({}),
        });
        assert_eq!(st.data.unwrap()["scope"], json!("window"));

        // 2. capture.toggleRecording 与 capture.toggleQuickFullscreenRecording 均转发至 OverlayHost
        let t_rec = br.dispatch_sync(RpcRequest {
            method: "capture.toggleRecording".to_string(),
            trace_id: "t-tog-1".to_string(),
            payload: json!({ "scope": "region" }),
        });
        assert!(t_rec.ok);
        let td1 = t_rec.data.unwrap();
        assert_eq!(td1["role"], json!("overlay"));
        assert_eq!(td1["method"], json!("capture.toggleRecording"));

        let t_qfs = br.dispatch_sync(RpcRequest {
            method: "capture.toggleQuickFullscreenRecording".to_string(),
            trace_id: "t-tog-2".to_string(),
            payload: json!({}),
        });
        assert!(t_qfs.ok);
        let td2 = t_qfs.data.unwrap();
        assert_eq!(td2["role"], json!("overlay"));
        assert_eq!(td2["method"], json!("capture.toggleQuickFullscreenRecording"));

        // 3. 关闭 /features/recording/enabled 后三条入口均应被拦截
        let _ = cfg.set_value("/features/recording/enabled", json!(false));
        let disabled_ov = br.dispatch_sync(RpcRequest {
            method: "recording.startOverlay".to_string(),
            trace_id: "t-dis-1".to_string(),
            payload: json!({ "mode": "fullscreen" }),
        });
        assert!(disabled_ov.ok);
        assert_eq!(disabled_ov.data.as_ref().unwrap()["success"], json!(false));
        assert!(
            disabled_ov.data.unwrap()["error"]
                .as_str()
                .unwrap_or("")
                .contains("E_FEATURE_DISABLED")
        );

        let disabled_tog = br.dispatch_sync(RpcRequest {
            method: "capture.toggleRecording".to_string(),
            trace_id: "t-dis-2".to_string(),
            payload: json!({}),
        });
        assert!(!disabled_tog.ok);
    }

    #[test]
    fn recording_inbound_countdown_mute_env_guard_send_to_back_and_cancel_cleanup() {
        use t3k_capture_record::{APPBAR_STATE_AUTOHIDE, EnvShowWindowCmd, EnvWindowZOrder};
        use crate::runtime_inbound::recording_inbound::test_env_spy::{self, SpyEnvEvent};
        use crate::settings_compat_rpc::tests::make_test_root;

        let root = make_test_root("RecInboundFullFlow");
        let coord = root.coordinator();
        test_env_spy::spy().clear_events();

        // 1. startConfirm (带倒计时 3s、隐藏图标/任务栏、旧别名音频字段与目标窗口句柄)
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "recording",
                "startConfirm",
                json!({
                    "sessionId": "rec_e2e_1",
                    "countdownSec": 3,
                    "recordSysAudio": false,
                    "recordMic": false,
                    "hideDesktopIcons": true,
                    "hideTaskbar": true,
                    "targetWindowHwnd": 7788
                }),
            ),
        );
        assert!(
            (coord.arbitrator().context_bits() & input_context_bits::RECORDING) != 0,
            "startConfirm 必须置位 input_context_bits::RECORDING"
        );
        assert!(
            coord.audio_bridge().session_status().paused,
            "countdownSec > 0 时音频会话必须以 start_paused=true 预热暂停"
        );
        let events_after_start = test_env_spy::spy().snapshot_events();
        assert!(events_after_start.contains(&SpyEnvEvent::Show(9001, EnvShowWindowCmd::Hide, false)));
        assert!(events_after_start.contains(&SpyEnvEvent::Show(9002, EnvShowWindowCmd::Hide, false)));
        assert!(events_after_start.contains(&SpyEnvEvent::AppBarSet(APPBAR_STATE_AUTOHIDE)));

        // 2. recording.syncStart 解除预热暂停并从 pts=0 起步
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event("recording", "syncStart", json!({ "sessionId": "rec_e2e_1" })),
        );
        assert!(
            !coord.audio_bridge().session_status().paused,
            "recording.syncStart 必须解除音频预热暂停"
        );

        // 3. WorkerMode::RecordEncode 静音/取消静音动作真实修改原子静音标志
        for (action, exp_mic, exp_sys) in [
            ("muteMic", true, false),
            ("muteSys", true, true),
            ("unmuteMic", false, true),
            ("unmuteSys", false, false),
        ] {
            handle_resident_inbound(
                &coord,
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc".to_string(),
                    id: 0,
                    target: "host".to_string(),
                    method: "overlay.delegateWorker".to_string(),
                    payload: json!({
                        "workerMode": "record-encode",
                        "action": action,
                        "params": {}
                    }),
                    trace_id: None,
                },
            );
            let st = coord.audio_bridge().capture_status();
            assert_eq!(st.microphone_muted, exp_mic, "action={action} mic_muted");
            assert_eq!(st.system_muted, exp_sys, "action={action} sys_muted");
        }

        // 4. recording.sendToBack 置底目标窗 (未传 hwnd 时自动回退会话记录的 7788)
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "recording",
                "sendToBack",
                json!({ "background": true }),
            ),
        );
        assert!(
            test_env_spy::spy()
                .snapshot_events()
                .contains(&SpyEnvEvent::ZOrder(7788, EnvWindowZOrder::BottomNoActivate))
        );

        // 5. recording.openShortcuts 正常路由不崩溃
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event("recording", "openShortcuts", json!({})),
        );

        // 6. WorkerMode::RecordEncode "cancel" 必须走 abort 停机并完整复位全部状态（严禁新拉进程）
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope {
                kind: "rpc".to_string(),
                id: 0,
                target: "host".to_string(),
                method: "overlay.delegateWorker".to_string(),
                payload: json!({
                    "workerMode": "record-encode",
                    "action": "cancel",
                    "params": { "sessionId": "rec_e2e_1" }
                }),
                trace_id: None,
            },
        );
        assert!(!coord.audio_bridge().session_status().running);
        assert_eq!(
            coord.arbitrator().context_bits() & input_context_bits::RECORDING,
            0,
            "cancel 后必须复位 input_context_bits::RECORDING"
        );
        let mod_st = root.bridge().dispatch_sync(RpcRequest {
            method: "captureRecord.getStatus".to_string(),
            trace_id: "t-after-cancel".to_string(),
            payload: json!({}),
        });
        assert_eq!(
            mod_st.data.unwrap()["state"],
            json!("idle"),
            "cancel 后必须复位 CaptureRecordFeatureModule 为 Idle"
        );
        let events_after_cancel = test_env_spy::spy().snapshot_events();
        assert!(events_after_cancel.contains(&SpyEnvEvent::Show(
            9001,
            EnvShowWindowCmd::ShowNoActivate,
            false
        )));
        assert!(events_after_cancel.contains(&SpyEnvEvent::Show(
            9002,
            EnvShowWindowCmd::ShowNoActivate,
            false
        )));
        assert!(events_after_cancel.contains(&SpyEnvEvent::AppBarSet(0)));
        assert!(events_after_cancel.contains(&SpyEnvEvent::ZOrder(
            7788,
            EnvWindowZOrder::TopNoActivate
        )));
    }

    #[test]
    fn record_encode_video_frame_delegation_reuses_single_bounded_worker_thread() {
        use crate::runtime_inbound::recording_inbound::{
            flush_video_frame_dispatcher_for_test, video_frame_dispatcher_stats_for_test,
        };
        use crate::settings_compat_rpc::tests::make_test_root;

        let root = make_test_root("RecVideoFrameNoSpawn");
        let coord = root.coordinator();
        let (_, before_frames) = video_frame_dispatcher_stats_for_test();

        for i in 0..25u64 {
            handle_resident_inbound(
                &coord,
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc".to_string(),
                    id: 0,
                    target: "host".to_string(),
                    method: "overlay.delegateWorker".to_string(),
                    payload: json!({
                        "workerMode": "record-encode",
                        "action": "video-frame",
                        "params": {
                            "pts": i * 33_333,
                            "width": 1280,
                            "height": 720,
                            "stride": 5120
                        }
                    }),
                    trace_id: None,
                },
            );
        }
        flush_video_frame_dispatcher_for_test();

        let (spawns, after_frames) = video_frame_dispatcher_stats_for_test();
        assert_eq!(
            spawns, 1,
            "25 帧 video-frame 转发只能复用单一常驻工作线程，严禁每帧新建 OS 线程"
        );
        assert!(
            after_frames >= before_frames + 25,
            "全部 25 帧必须经单线程工作队列串行处理完毕: before={before_frames}, after={after_frames}"
        );
    }

    #[test]
    fn w4d_2d_inbound_contracts_ocr_capture_recording_workflows_lua_remapper_dialog_and_search() {
        use crate::runtime_inbound::{
            capture_sync::{build_capture_toolbar_config_payload, is_capture_toolbar_sync_config_key},
            ocr_bridge::resolve_ocr_dispatch_options,
        };
        use crate::settings_compat_rpc::tests::make_test_root;
        use t3k_hooks::constants::{
            HOTKEY_CONVERT_CHINESE_SCRIPT, HOTKEY_QUICK_TRANSLATE_ZH_CONVERT,
            named_hotkey_zh_convert_peer,
        };

        let root = make_test_root("W4D2DContracts");
        let coord = root.coordinator();
        let cfg = root.config();

        // 1. P0-A3: /spotlight/shakeThreshold & /spotlight/shakeMinDistance
        let _ = cfg.set_value("/spotlight/triggerShakeMouse", json!(true));
        let _ = cfg.set_value("/spotlight/shakeThreshold", json!(7));
        let _ = cfg.set_value("/spotlight/shakeMinDistance", json!(260));
        let aux = crate::runtime_inbound::input_bridges::aux_runtime();
        aux.sync_spotlight_mouse_flags(&cfg);
        let (rev, dist) = {
            let sc = aux.spotlight_shake_cfg.lock().unwrap();
            (sc.reversal_threshold, sc.min_distance_dip)
        };
        assert_eq!((rev, dist), (7, 260));

        // 2. P0-03 & P0-04: /workflows/items 注销禁用/删除工作流 + Convert Chinese Script 互认
        assert_eq!(
            named_hotkey_zh_convert_peer(HOTKEY_CONVERT_CHINESE_SCRIPT),
            Some(HOTKEY_QUICK_TRANSLATE_ZH_CONVERT)
        );
        let _ = cfg.set_value(
            "/workflows/items",
            json!([
                { "id": "wf_keep", "enabled": true, "hotkey": "Ctrl+Alt+Shift+J" },
                { "id": "wf_temp", "enabled": true, "hotkey": "Ctrl+Alt+Shift+K" }
            ]),
        );
        sync_workflow_hotkeys_from_config(&coord);
        assert!(coord.hotkeys().snapshot_entry("Workflow: wf_temp").is_some());

        let _ = cfg.set_value(
            "/workflows/items",
            json!([
                { "id": "wf_keep", "enabled": true, "hotkey": "Ctrl+Alt+Shift+J" },
                { "id": "wf_temp", "enabled": false, "hotkey": "Ctrl+Alt+Shift+K" }
            ]),
        );
        sync_workflow_hotkeys_from_config(&coord);
        assert!(coord.hotkeys().snapshot_entry("Workflow: wf_keep").is_some());
        assert!(coord.hotkeys().snapshot_entry("Workflow: wf_temp").is_none());

        // 3. P0-16: /capture/shortcut* + detectGranularity + cornerRadius
        assert!(is_capture_toolbar_sync_config_key("/capture/shortcutPin"));
        assert!(is_capture_toolbar_sync_config_key("/capture/detectGranularity"));
        assert!(is_capture_toolbar_sync_config_key("/capture/cornerRadius"));
        assert!(is_capture_toolbar_sync_config_key("/screenshot/cornerRadius"));
        let _ = cfg.set_value("/capture/shortcutPin", json!("MouseMiddle"));
        let _ = cfg.set_value("/capture/detectGranularity", json!("window"));
        let _ = cfg.set_value("/capture/cornerRadius", json!(12));
        let cap_payload = build_capture_toolbar_config_payload(&cfg, Some("/capture/shortcutPin"));
        assert_eq!(cap_payload["actionShortcuts"]["pin"], json!("MouseMiddle"));
        assert_eq!(cap_payload["detectGranularity"], json!("window"));
        assert_eq!(cap_payload["cornerRadius"], json!(12));

        // 4. P0-21: OCR VLM & WinRT windows 参数归一化（未配置 /ocr/engine 默认对齐 SSOT "auto"）
        let opts_default = resolve_ocr_dispatch_options(&cfg, coord.data_dir(), &json!({}));
        assert_eq!(opts_default.engine, "auto");
        let _ = cfg.set_value("/ocr/engine", json!("windows"));
        let _ = cfg.set_value("/ocr/modelTier", json!("server"));
        let _ = cfg.set_value("/ocr/scriptMode", json!("latin"));
        let _ = cfg.set_value("/ocr/computeBackend", json!("cpu"));
        let _ = cfg.set_value("/ocr/safeCpuMode", json!(true));
        let opts_win = resolve_ocr_dispatch_options(&cfg, coord.data_dir(), &json!({}));
        assert_eq!(opts_win.engine, "windows");
        assert_eq!(opts_win.model_dir, "__winrt_only__");
        assert_eq!(opts_win.model_tier, "server");
        assert_eq!(opts_win.script_mode, "latin");
        assert!(opts_win.safe_cpu_mode);

        // 5. P1 recording.configPatch 回写 ConfigStore
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope {
                kind: "rpc".to_string(),
                id: 0,
                target: "recording".to_string(),
                method: "configPatch".to_string(),
                payload: json!({ "patch": { "fps": 60, "format": "mp4_h265" } }),
                trace_id: None,
            },
        );
        assert_eq!(cfg.get_value("/recording/fps"), Some(json!(60)));
        assert_eq!(cfg.get_value("/recording/format"), Some(json!("mp4_h265")));

        // 6. P0-29: lua.execute 运行时挂载
        wire_hot_corner_interceptor(&coord);
        let lua_resp = root.dispatch_rpc(RpcRequest {
            method: "lua.execute".to_string(),
            trace_id: "lua-exec-1".to_string(),
            payload: json!({ "script": "t3k.log.info('ok')" }),
        });
        if cfg!(feature = "lua-runtime") {
            assert!(lua_resp.ok && lua_resp.data.unwrap()["success"] == json!(true));
        } else {
            assert!(!lua_resp.ok);
        }

        // 7. P0-30: input_exec 内置命令解析与日期时间占位符展开
        assert_eq!(
            crate::input_exec::resolve_builtin_command_from_input("OpenSuperPanel"),
            Some(t3k_actions::BuiltinCommand::OpenSuperPanel)
        );
        assert_eq!(
            crate::input_exec::resolve_builtin_command_from_input("52"),
            Some(t3k_actions::BuiltinCommand::OpenSuperPanel)
        );
        let expanded =
            crate::input_exec::expand_remapper_text_placeholders("D={{date}} T={{time}} DT={{datetime}}");
        assert!(!expanded.contains("{{date}}") && !expanded.contains("{{time}}") && !expanded.contains("{{datetime}}"));

        // 8. P0-31 dialog 双向联动 + P2 search plugins.setEnabled 0 唤醒同步
        let _ = root.dispatch_rpc(RpcRequest {
            method: "dialog.addFavorite".to_string(),
            trace_id: "dlg-fav-1".to_string(),
            payload: json!({ "path": r"C:\Windows" }),
        });
        assert!(
            cfg.get_value("/dialog/favorites")
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .any(|x| x == &json!(r"C:\Windows"))
        );
        let _ = cfg.set_value("/plugins/dialog_enhancer/enabled", json!(false));
        let dlg_cfg = root
            .dispatch_rpc(RpcRequest {
                method: "dialog.getConfig".to_string(),
                trace_id: "dlg-cfg-1".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(dlg_cfg["enabled"], json!(false));

        let _ = cfg.set_value("/plugins/search/enabled", json!(false));
        let srch_cfg = root
            .dispatch_rpc(RpcRequest {
                method: "search.getSettings".to_string(),
                trace_id: "srch-plug-1".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(srch_cfg["enabled"], json!(false));
        assert!(root.registry().resident_pid(ResidentRole::SearchService).is_none());
    }

    #[test]
    fn switchable_os_hotkey_backend_forwards_last_os_error() {
        struct ErrorBackend(u32);
        impl t3k_hooks::OsHotkeyBackend for ErrorBackend {
            fn register_os_hotkey(&self, _id: i32, _def: &t3k_hooks::HotkeyDef) -> bool {
                false
            }
            fn unregister_os_hotkey(&self, _id: i32) {}
            fn last_os_error(&self) -> u32 {
                self.0
            }
            fn probe_external_occupied(&self, _def: &t3k_hooks::HotkeyDef) -> bool {
                false
            }
            fn register_hook_hotkey(
                &self,
                _id: i32,
                _def: t3k_hooks::HotkeyDef,
                _name: &str,
                _callback: t3k_hooks::HookHotkeyCallback,
                _high_priority: bool,
                _allow_during_fullscreen: bool,
            ) {
            }
            fn set_hook_allow_during_fullscreen(&self, _id: i32, _allow: bool) {}
            fn unregister_hook_hotkey(&self, _id: i32) {}
            fn set_hook_paused(&self, _paused: bool) {}
            fn set_hook_fullscreen_suspended(&self, _suspended: bool) {}
            fn set_hook_remote_suspended(&self, _suspended: bool) {}
        }

        let sw = SwitchableOsHotkeyBackend::with_deferred();
        sw.swap_backend(Arc::new(ErrorBackend(1408)));
        assert_eq!(sw.last_os_error(), 1408);
        sw.swap_backend(Arc::new(ErrorBackend(5)));
        assert_eq!(sw.last_os_error(), 5);
    }

    #[test]
    fn capture_toggle_watermark_clears_legacy_watermark_enabled() {
        let root = crate::settings_compat_rpc::tests::make_test_root("ToggleWmClean");
        let coord = root.coordinator();
        let cfg = root.config();

        let _ = cfg.set_value("/capture/watermark", json!({ "text": "Tools3000" }));
        let _ = cfg.set_value("/capture/watermark/enabled", json!(true));

        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event("capture", "toggleWatermark", json!({ "enabled": true })),
        );
        assert_eq!(cfg.get_value("/capture/watermarkEnabled"), Some(json!(true)));
        assert_eq!(cfg.get_value("/capture/watermark/enabled"), None);

        let _ = cfg.set_value("/capture/watermark/enabled", json!(true));
        handle_resident_inbound(
            &coord,
            ResidentRole::OverlayHost,
            &HostEnvelope::event("capture", "toggleWatermark", json!({})),
        );
        assert_eq!(cfg.get_value("/capture/watermarkEnabled"), Some(json!(false)));
        assert_eq!(cfg.get_value("/capture/watermark/enabled"), None);
    }

    #[test]
    fn dialog_bidirectional_sync_is_isolated_across_concurrent_threads() {
        use std::sync::Barrier;

        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);

        let h1 = std::thread::spawn(move || {
            let root = crate::settings_compat_rpc::tests::make_test_root("DialogConcA");
            let cfg = root.config();
            b1.wait();
            for round in 0..20 {
                let _ = cfg.set_value("/plugins/dialogenhancer/enabled", json!(round % 2 == 0));
                let target = if round % 2 == 0 {
                    r"C:\Windows"
                } else {
                    r"C:\Users"
                };
                let resp = root.dispatch_rpc(RpcRequest {
                    method: "dialog.addFavorite".to_string(),
                    trace_id: format!("conc-a-{round}"),
                    payload: json!({ "path": target }),
                });
                assert!(resp.ok, "thread A addFavorite failed: {:?}", resp.error);
            }
            let favs = cfg
                .get_value("/dialog/favorites")
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            assert!(
                favs.iter().any(|x| x == &json!(r"C:\Windows"))
                    && favs.iter().any(|x| x == &json!(r"C:\Users")),
                "thread A /dialog/favorites lost entries: {favs:?}"
            );
            let _ = std::fs::remove_dir_all(root.supervisor().data_dir());
        });

        let h2 = std::thread::spawn(move || {
            let root = crate::settings_compat_rpc::tests::make_test_root("DialogConcB");
            let cfg = root.config();
            b2.wait();
            for round in 0..20 {
                let _ = cfg.set_value("/plugins/dialogenhancer/enabled", json!(round % 2 != 0));
                let target = if round % 2 == 0 {
                    r"C:\Program Files"
                } else {
                    r"C:\Windows"
                };
                let resp = root.dispatch_rpc(RpcRequest {
                    method: "dialog.addFavorite".to_string(),
                    trace_id: format!("conc-b-{round}"),
                    payload: json!({ "path": target }),
                });
                assert!(resp.ok, "thread B addFavorite failed: {:?}", resp.error);
            }
            let favs = cfg
                .get_value("/dialog/favorites")
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            assert!(
                favs.iter().any(|x| x == &json!(r"C:\Windows"))
                    && favs.iter().any(|x| x == &json!(r"C:\Program Files")),
                "thread B /dialog/favorites lost entries: {favs:?}"
            );
            let _ = std::fs::remove_dir_all(root.supervisor().data_dir());
        });

        h1.join().expect("thread A panicked");
        h2.join().expect("thread B panicked");
    }
