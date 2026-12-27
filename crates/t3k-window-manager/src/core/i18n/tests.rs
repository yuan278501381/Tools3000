    use super::*;

    fn contains_han_script(s: &str) -> bool {
        s.chars().any(|c| {
            matches!(
                c as u32,
                0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2A6DF
            )
        })
    }

    fn contains_unicode_emoji(s: &str) -> bool {
        s.chars().any(|c| {
            let u = c as u32;
            matches!(
                u,
                0x1F000..=0x1FAFF
                    | 0x231A..=0x231B
                    | 0x23E9..=0x23FA
                    | 0x2600..=0x26FF
                    | 0x2700..=0x27BF
                    | 0x2B50
                    | 0x2B55
                    | 0xFE0F
                    | 0x200D
            )
        })
    }

    #[test]
    fn parses_all_16_bcp47_tags_aliases_and_auto_fallback() {
        let cases = [
            ("zh-CN", WindowKitLanguage::ZhCN),
            ("zh", WindowKitLanguage::ZhCN),
            ("zh_Hans", WindowKitLanguage::ZhCN),
            ("zh-Hans-CN", WindowKitLanguage::ZhCN),
            ("zh-SG", WindowKitLanguage::ZhCN),
            ("chs", WindowKitLanguage::ZhCN),
            ("zh-TW", WindowKitLanguage::ZhTW),
            ("zh-HK", WindowKitLanguage::ZhTW),
            ("zh-MO", WindowKitLanguage::ZhTW),
            ("zh_Hant_TW", WindowKitLanguage::ZhTW),
            ("zh-Hant-HK", WindowKitLanguage::ZhTW),
            ("cht", WindowKitLanguage::ZhTW),
            ("en-US", WindowKitLanguage::EnUS),
            ("en", WindowKitLanguage::EnUS),
            ("en-GB", WindowKitLanguage::EnUS),
            ("en-AU", WindowKitLanguage::EnUS),
            ("ja-JP", WindowKitLanguage::JaJP),
            ("ja", WindowKitLanguage::JaJP),
            ("ko-KR", WindowKitLanguage::KoKR),
            ("ko", WindowKitLanguage::KoKR),
            ("ru-RU", WindowKitLanguage::RuRU),
            ("ru", WindowKitLanguage::RuRU),
            ("pt-BR", WindowKitLanguage::PtBR),
            ("pt-PT", WindowKitLanguage::PtBR),
            ("pt", WindowKitLanguage::PtBR),
            ("es-ES", WindowKitLanguage::EsES),
            ("es-419", WindowKitLanguage::EsES),
            ("es-MX", WindowKitLanguage::EsES),
            ("de-DE", WindowKitLanguage::DeDE),
            ("de-AT", WindowKitLanguage::DeDE),
            ("de-CH", WindowKitLanguage::DeDE),
            ("fr-FR", WindowKitLanguage::FrFR),
            ("fr-CA", WindowKitLanguage::FrFR),
            ("fr-CH", WindowKitLanguage::FrFR),
            ("pl-PL", WindowKitLanguage::PlPL),
            ("pl", WindowKitLanguage::PlPL),
            ("tr-TR", WindowKitLanguage::TrTR),
            ("tr", WindowKitLanguage::TrTR),
            ("vi-VN", WindowKitLanguage::ViVN),
            ("vi", WindowKitLanguage::ViVN),
            ("it-IT", WindowKitLanguage::ItIT),
            ("it-CH", WindowKitLanguage::ItIT),
            ("id-ID", WindowKitLanguage::IdID),
            ("in-ID", WindowKitLanguage::IdID),
            ("in", WindowKitLanguage::IdID),
            ("ar-SA", WindowKitLanguage::ArSA),
            ("ar-EG", WindowKitLanguage::ArSA),
            ("ar-AE", WindowKitLanguage::ArSA),
        ];
        for (raw, expected) in cases {
            assert_eq!(
                WindowKitLanguage::from_tag(raw),
                expected,
                "failed parsing tag '{raw}'"
            );
            assert_eq!(
                WindowKitLanguage::from_explicit_tag(raw),
                expected,
                "failed explicit parsing tag '{raw}'"
            );
        }

        // Round-trip canonical tags
        for lang in WindowKitLanguage::ALL {
            assert_eq!(WindowKitLanguage::from_tag(lang.tag()), lang);
        }

        // auto / system / empty delegate to detect_system()
        let sys = WindowKitLanguage::detect_system();
        assert_eq!(WindowKitLanguage::from_tag("auto"), sys);
        assert_eq!(WindowKitLanguage::from_tag("SYSTEM"), sys);
        assert_eq!(WindowKitLanguage::from_tag("   "), sys);

        // resolve_with_fallback honors primary override, falls back to config when empty, never defaults to ZhCN
        assert_eq!(
            WindowKitLanguage::resolve_with_fallback("de-DE", "zh-CN"),
            WindowKitLanguage::DeDE
        );
        assert_eq!(
            WindowKitLanguage::resolve_with_fallback("", "ru-RU"),
            WindowKitLanguage::RuRU
        );
        assert_eq!(
            WindowKitLanguage::resolve_with_fallback("xx-ZZ", "zh-CN"),
            WindowKitLanguage::EnUS
        );
    }

    #[test]
    fn non_english_and_unknown_tags_never_resolve_to_chinese() {
        let non_zh = [
            "ru-RU", "ja-JP", "ko-KR", "pt-BR", "es-ES", "de-DE", "fr-FR", "pl-PL", "tr-TR",
            "vi-VN", "it-IT", "id-ID", "ar-SA", "xx-YY", "nl-NL", "uk-UA", "sv-SE", "cs-CZ",
        ];
        for raw in non_zh {
            let resolved = WindowKitLanguage::from_tag(raw);
            assert_ne!(
                resolved,
                WindowKitLanguage::ZhCN,
                "P0 regression: '{raw}' must NEVER resolve to ZhCN"
            );
            assert_ne!(
                resolved,
                WindowKitLanguage::ZhTW,
                "P0 regression: '{raw}' must NEVER resolve to ZhTW"
            );
        }
        assert_eq!(WindowKitLanguage::from_tag("xx-YY"), WindowKitLanguage::EnUS);
        assert_eq!(WindowKitLanguage::from_tag("nl-NL"), WindowKitLanguage::EnUS);
    }

    #[test]
    fn maps_all_16_win32_lang_ids_and_rtl_and_fonts_accurately() {
        let langid_cases: &[(u16, WindowKitLanguage)] = &[
            (0x0804, WindowKitLanguage::ZhCN), // zh-CN
            (0x1004, WindowKitLanguage::ZhCN), // zh-SG
            (0x0404, WindowKitLanguage::ZhTW), // zh-TW
            (0x0C04, WindowKitLanguage::ZhTW), // zh-HK
            (0x1404, WindowKitLanguage::ZhTW), // zh-MO
            (0x0409, WindowKitLanguage::EnUS), // en-US
            (0x0809, WindowKitLanguage::EnUS), // en-GB
            (0x0411, WindowKitLanguage::JaJP), // ja-JP
            (0x0412, WindowKitLanguage::KoKR), // ko-KR
            (0x0419, WindowKitLanguage::RuRU), // ru-RU
            (0x0416, WindowKitLanguage::PtBR), // pt-BR
            (0x0C0A, WindowKitLanguage::EsES), // es-ES
            (0x0407, WindowKitLanguage::DeDE), // de-DE
            (0x040C, WindowKitLanguage::FrFR), // fr-FR
            (0x0415, WindowKitLanguage::PlPL), // pl-PL
            (0x041F, WindowKitLanguage::TrTR), // tr-TR
            (0x042A, WindowKitLanguage::ViVN), // vi-VN
            (0x0410, WindowKitLanguage::ItIT), // it-IT
            (0x0421, WindowKitLanguage::IdID), // id-ID
            (0x0401, WindowKitLanguage::ArSA), // ar-SA
            (0x0413, WindowKitLanguage::EnUS), // nl-NL -> EnUS fallback
            (0x0422, WindowKitLanguage::EnUS), // uk-UA -> EnUS fallback
        ];
        for &(id, expected) in langid_cases {
            assert_eq!(
                WindowKitLanguage::from_windows_langid(id),
                expected,
                "LANGID 0x{id:04X} mapped unexpectedly"
            );
            assert_eq!(
                WindowKitLanguage::from_win32_lang_id(id),
                expected,
                "from_win32_lang_id alias mismatch for 0x{id:04X}"
            );
        }

        // Verify exact count of forbid_han_script locales == 13 (all except ZhCN, ZhTW, JaJP)
        let non_han_count = WindowKitLanguage::ALL
            .iter()
            .filter(|l| l.forbid_han_script())
            .count();
        assert_eq!(non_han_count, 13);

        // Only ArSA is RTL
        for lang in WindowKitLanguage::ALL {
            assert_eq!(lang.is_rtl(), lang == WindowKitLanguage::ArSA);
        }

        // Font family matrix matches languages.manifest.json
        assert_eq!(WindowKitLanguage::ZhCN.preferred_font_family(), "Microsoft YaHei UI");
        assert_eq!(WindowKitLanguage::ZhTW.preferred_font_family(), "Microsoft JhengHei UI");
        assert_eq!(WindowKitLanguage::JaJP.preferred_font_family(), "Yu Gothic UI");
        assert_eq!(WindowKitLanguage::KoKR.preferred_font_family(), "Malgun Gothic");
        for lang in [
            WindowKitLanguage::EnUS,
            WindowKitLanguage::RuRU,
            WindowKitLanguage::PtBR,
            WindowKitLanguage::EsES,
            WindowKitLanguage::DeDE,
            WindowKitLanguage::FrFR,
            WindowKitLanguage::PlPL,
            WindowKitLanguage::TrTR,
            WindowKitLanguage::ViVN,
            WindowKitLanguage::ItIT,
            WindowKitLanguage::IdID,
            WindowKitLanguage::ArSA,
        ] {
            assert_eq!(lang.preferred_font_family(), "Segoe UI");
        }
    }

    #[test]
    fn all_16_languages_have_complete_non_empty_zero_emoji_and_script_pure_translations() {
        for lang in WindowKitLanguage::ALL {
            for &key in UiKey::ALL {
                let val = lang.text(key);
                assert!(
                    !val.trim().is_empty(),
                    "empty translation for {:?}::{:?}",
                    lang,
                    key
                );
                assert!(
                    !contains_unicode_emoji(val),
                    "Unicode emoji forbidden in {:?}::{:?}: '{}'",
                    lang,
                    key,
                    val
                );
                if lang.forbid_han_script() {
                    assert!(
                        !contains_han_script(val),
                        "Han script forbidden in {:?}::{:?}: '{}'",
                        lang,
                        key,
                        val
                    );
                }
            }

            // Also verify every formatted message helper across all 16 languages
            let formatted_samples = [
                lang.snap_zones_banner("Demo", 3),
                lang.desktop_n(2),
                lang.edit_named_title("Demo"),
                lang.ed_zone_n(1),
                lang.ed_btn_undo(4),
                lang.ed_toast_merged(3),
                lang.ed_toast_applied_preset("Demo"),
                lang.ed_toast_captured(2),
                lang.ed_marquee_release(2),
                lang.ed_snap_tag("Code.exe"),
                lang.cap_hint(5),
                lang.ws_progress_collapsed(2, 4, 1),
                lang.ws_progress_ready(4, 4),
                lang.wshub_toast_copied("Demo"),
                lang.wshub_toast_terminal("Demo"),
                lang.wshub_toast_launched("Demo"),
                lang.wshub_dialog_banner("Notepad"),
                lang.tray_restore_one("Notepad"),
                lang.tray_restore_all(3),
                lang.tray_fallback_tip("notepad.exe"),
            ];
            for (idx, sample) in formatted_samples.iter().enumerate() {
                assert!(
                    !sample.trim().is_empty(),
                    "empty formatted sample #{idx} for {:?}",
                    lang
                );
                assert!(
                    !contains_unicode_emoji(sample),
                    "Unicode emoji forbidden in formatted sample #{idx} for {:?}: '{}'",
                    lang,
                    sample
                );
                if lang.forbid_han_script() {
                    assert!(
                        !contains_han_script(sample),
                        "Han script forbidden in formatted sample #{idx} for {:?}: '{}'",
                        lang,
                        sample
                    );
                }
            }

            // Verify brand tokens SnapZones and Tools3000 are preserved verbatim across all 16 languages
            assert!(
                lang.text(UiKey::HubTitle).contains("SnapZones"),
                "HubTitle for {:?} must keep brand token 'SnapZones'",
                lang
            );
            assert!(
                lang.tray_fallback_tip("app.exe").contains("Tools3000"),
                "tray_fallback_tip for {:?} must keep brand token 'Tools3000'",
                lang
            );
        }

        // Verify glossary.json canonical Workspaces translations across all 16 languages
        let expected_workspaces = [
            (WindowKitLanguage::ZhCN, "工作区快照"),
            (WindowKitLanguage::ZhTW, "工作區快照"),
            (WindowKitLanguage::EnUS, "Workspaces"),
            (WindowKitLanguage::JaJP, "ワークスペース"),
            (WindowKitLanguage::KoKR, "작업 공간"),
            (WindowKitLanguage::RuRU, "Рабочие пространства"),
            (WindowKitLanguage::PtBR, "Espaços de trabalho"),
            (WindowKitLanguage::EsES, "Espacios de trabajo"),
            (WindowKitLanguage::DeDE, "Arbeitsbereiche"),
            (WindowKitLanguage::FrFR, "Espaces de travail"),
            (WindowKitLanguage::PlPL, "Obszary robocze"),
            (WindowKitLanguage::TrTR, "Çalışma Alanları"),
            (WindowKitLanguage::ViVN, "Không gian làm việc"),
            (WindowKitLanguage::ItIT, "Aree di lavoro"),
            (WindowKitLanguage::IdID, "Ruang Kerja"),
            (WindowKitLanguage::ArSA, "مساحات العمل"),
        ];
        for (lang, expected) in expected_workspaces {
            assert_eq!(lang.text(UiKey::WsHubTitle), expected);
        }

        // Verify non-English languages are genuinely localized (not stuck on English/Chinese)
        assert_ne!(
            WindowKitLanguage::RuRU.text(UiKey::HubSave),
            WindowKitLanguage::EnUS.text(UiKey::HubSave)
        );
        assert_ne!(
            WindowKitLanguage::DeDE.text(UiKey::HubCancel),
            WindowKitLanguage::EnUS.text(UiKey::HubCancel)
        );
        assert_ne!(
            WindowKitLanguage::ArSA.text(UiKey::WsHubTitle),
            WindowKitLanguage::EnUS.text(UiKey::WsHubTitle)
        );
        assert_ne!(
            WindowKitLanguage::ZhTW.text(UiKey::HubSave),
            WindowKitLanguage::ZhCN.text(UiKey::HubSave)
        );
    }
