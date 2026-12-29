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
