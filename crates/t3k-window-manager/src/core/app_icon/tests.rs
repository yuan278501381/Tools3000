use super::*;

    #[test]
    fn manifest_parser_selects_matching_application_and_ignores_comments_and_ms_resource() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
                 xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
          <!-- <Application Id="App" Executable="Fake.exe"><uap:VisualElements Square44x44Logo="Assets\Fake.png"/></Application> -->
          <Properties>
            <Logo>Assets\StoreLogo.png</Logo>
          </Properties>
          <Applications>
            <Application Id="ClockWidgets" Executable="ClockWidgets\ClockWidgets.exe">
              <uap:VisualElements Square44x44Logo="Assets\WidgetLogo.png" />
            </Application>
            <Application Id="App" Executable="Time.exe">
              <uap:VisualElements Square44x44Logo="Assets\AlarmsAppList.png" Square150x150Logo="Assets\AlarmsMedTile.png" />
            </Application>
            <Application Id="Indirect" Executable="Indirect.exe">
              <uap:VisualElements Square44x44Logo="ms-resource:Files/Assets/Logo.png" Square150x150Logo="Assets\Fallback150.png" />
            </Application>
          </Applications>
        </Package>"#;

        let by_id = select_manifest_logo_candidates(xml, "App", "C:\\WindowsApps\\Time.exe");
        assert_eq!(
            by_id,
            vec![
                "Assets\\AlarmsAppList.png",
                "Assets\\AlarmsMedTile.png",
                "Assets\\StoreLogo.png"
            ]
        );

        let by_exe = select_manifest_logo_candidates(xml, "", "C:\\Pkg\\ClockWidgets\\ClockWidgets.exe");
        assert_eq!(
            by_exe,
            vec!["Assets\\WidgetLogo.png", "Assets\\StoreLogo.png"]
        );

        let indirect = select_manifest_logo_candidates(xml, "Indirect", "");
        assert_eq!(
            indirect,
            vec!["Assets\\Fallback150.png", "Assets\\StoreLogo.png"]
        );
    }

    #[test]
    fn mrt_selector_prefers_theme_matched_unplated_exact_size_and_rejects_high_contrast() {
        let files: Vec<String> = [
            "AlarmsAppList.scale-200.png",
            "AlarmsAppList.targetsize-48.png",
            "AlarmsAppList.targetsize-48_contrast-black.png",
            "AlarmsAppList.targetsize-48_altform-unplated_contrast-black.png",
            "AlarmsAppList.targetsize-48_altform-lightunplated_contrast-white.png",
            "AlarmsAppList.targetsize-32_altform-lightunplated.png",
            "AlarmsAppList.targetsize-48_altform-lightunplated.png",
            "AlarmsAppList.targetsize-48_altform-unplated.png",
            "AlarmsAppList.targetsize-64_altform-lightunplated.png",
            "AlarmsAppListWide.targetsize-48_altform-lightunplated.png",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        // 浅色主题 + 48px -> 精准命中 targetsize-48_altform-lightunplated.png（跳过 contrast-black/white）
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &files, 48, false),
            Some("AlarmsAppList.targetsize-48_altform-lightunplated.png")
        );
        // 深色主题 + 48px -> 精准命中 targetsize-48_altform-unplated.png
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &files, 48, true),
            Some("AlarmsAppList.targetsize-48_altform-unplated.png")
        );
        // 浅色主题 + 40px（无精确 40px 时优先向下缩小的 48px 而非放大 32px）
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &files, 40, false),
            Some("AlarmsAppList.targetsize-48_altform-lightunplated.png")
        );
        // 严禁把前缀撞车的 AlarmsAppListWide 误判为 AlarmsAppList
        let prefix_trap = vec![
            "AlarmsAppListWide.targetsize-48_altform-lightunplated.png".to_string(),
            "AlarmsAppList.scale-200.png".to_string(),
        ];
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &prefix_trap, 48, false),
            Some("AlarmsAppList.scale-200.png")
        );
    }

    #[test]
    fn mrt_selector_falls_back_cleanly_when_only_unplated_exists() {
        let terminal_files: Vec<String> = [
            "Square44x44Logo.scale-100.png",
            "Square44x44Logo.scale-200.png",
            "Square44x44Logo.targetsize-24_altform-unplated.png",
            "Square44x44Logo.targetsize-48_altform-unplated.png",
            "Square44x44Logo.targetsize-48_altform-unplated_contrast-black.png",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        // 浅色主题下若包仅提供 altform-unplated，应平滑回退至 altform-unplated 而非退回 plated scale-200
        assert_eq!(
            select_best_mrt_candidate_name("Square44x44Logo", &terminal_files, 48, false),
            Some("Square44x44Logo.targetsize-48_altform-unplated.png")
        );
    }

    #[test]
    fn dpi_icon_size_scales_sharply_for_high_dpi_displays() {
        assert_eq!(compute_icon_target_px_for_dpi(96), 32);
        assert_eq!(compute_icon_target_px_for_dpi(120), 40);
        assert_eq!(compute_icon_target_px_for_dpi(144), 48);
        assert_eq!(compute_icon_target_px_for_dpi(192), 64);
        assert_eq!(compute_icon_target_px_for_dpi(240), 80);
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn rgba8_roundtrips_to_hicon_and_png_data_url_without_leaks() {
        let mut rgba = vec![0u8; 32 * 32 * 4];
        for y in 4..28 {
            for x in 4..28 {
                let off = (y * 32 + x) * 4;
                rgba[off] = 42;
                rgba[off + 1] = 160;
                rgba[off + 2] = 240;
                rgba[off + 3] = 255;
            }
        }
        let icon = rgba8_to_owned_hicon(32, 32, &rgba).expect("rgba8_to_owned_hicon must succeed");
        assert!(!icon.hicon.is_invalid());
        let data_url =
            rgba8_to_png_data_url(32, 32, &rgba).expect("rgba8_to_png_data_url must succeed");
        assert!(data_url.starts_with("data:image/png;base64,iVBORw0KGgo"));
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn real_windows_clock_uwp_extracts_transparent_colorful_icon_via_manifest_and_shell() {
        // 实机防回退验收：若本机安装了 Windows 自带「时钟」(Microsoft.WindowsAlarms)，
        // 必须能同时经由 Package Manifest + WIC 与 Shell AppsFolder 提取出高分辨率透明彩色图标，
        // 彻底杜绝白底蓝窗默认通用 EXE 图标回退！
        let windows_apps = Path::new(r"C:\Program Files\WindowsApps");
        let aumid = "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App";

        // 1. 验证 Tier 3 Shell AppsFolder 权威通道
        if let Some((w, h, rgba)) = extract_shell_apps_folder_image_rgba8(aumid, 48) {
            assert!(w >= 32 && h >= 32);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 200),
                "Shell AppsFolder Clock icon must have opaque foreground pixels"
            );
        }

        // 2. 若能定位到实际时钟包目录，验证 Tier 2 Manifest + 未镀底 PNG 透明背景与彩色内容
        if let Ok(output) = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-AppxPackage -Name Microsoft.WindowsAlarms | Select-Object -First 1).InstallLocation",
            ])
            .output()
        {
            let loc = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !loc.is_empty() && Path::new(&loc).starts_with(windows_apps) {
                let pkg_root = PathBuf::from(&loc);
                let exe = pkg_root.join("Time.exe");
                let asset = resolve_package_best_icon_file(
                    &pkg_root,
                    "App",
                    exe.to_str().unwrap_or(""),
                    48,
                    false,
                )
                .expect("Windows Clock AppxManifest must resolve an unplated targetsize PNG");
                let fname = asset
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                assert!(
                    fname.contains("unplated") && !fname.contains("contrast-"),
                    "Clock asset must be normal colorful unplated icon, got: {fname}"
                );
                let (w, h, rgba) =
                    load_image_file_to_rgba8(&asset, 48).expect("WIC must decode Clock PNG");
                assert_eq!((w, h), (48, 48));
                // 透明无镀底校验：顶角全透明且包含显著透明边缘（绝非全不透明实心磁贴方块；
                // Fluent 时钟底座投影可能触及底角半透明 alpha，故校验顶角全透明 + 总透明像素数）
                let top_left_a = rgba[3];
                let top_right_a = rgba[(47 * 4) + 3];
                let transparent_count = rgba.as_chunks::<4>().0.iter().filter(|px| px[3] < 16).count();
                assert!(
                    top_left_a < 16 && top_right_a < 16 && transparent_count > 150,
                    "Unplated Clock icon must have transparent background, got top_alphas=({top_left_a},{top_right_a}), transparent_px={transparent_count}"
                );
                // 彩色表盘内容校验：中心区域存在显著可见像素
                let visible_count = rgba.as_chunks::<4>().0.iter().filter(|px| px[3] > 180).count();
                assert!(
                    visible_count > 300,
                    "Clock icon must contain rich visible pixels, got {visible_count}"
                );
            }
        }
    }
