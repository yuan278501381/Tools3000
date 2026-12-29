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
