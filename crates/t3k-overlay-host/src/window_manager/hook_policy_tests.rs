    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

    #[test]
    fn phys_mods_tracks_keys_ignores_injected_and_bridges_async_race() {
        let mut mods = 0u32;
        let mut t_lctrl = 0u32;
        let mut s_lctrl = 0u32;

        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods, t_lctrl, s_lctrl, VK_LMENU.0, 0x38, 0, 1000, true, false,
        );
        assert_ne!(mods & PHYS_MOD_LALT, 0);
        let eff = resolve_effective_mods(mods, 0, WM_KEYDOWN, false, false, false, false, false);
        assert!(eff.alt);
        assert!(!eff.ctrl);

        let (mods_inj, _, _) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LCONTROL.0,
            0x1D,
            LLKHF_INJECTED.0,
            1005,
            true,
            false,
        );
        assert_eq!(mods_inj, mods);

        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods, t_lctrl, s_lctrl, VK_LSHIFT.0, 0x2A, 0, 1010, true, false,
        );
        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LWIN.0,
            0x5B,
            LLKHF_EXTENDED.0,
            1012,
            true,
            false,
        );
        let eff2 = resolve_effective_mods(mods, 0, WM_KEYDOWN, false, false, false, false, false);
        assert!(eff2.alt && eff2.shift && eff2.win && !eff2.ctrl);

        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods, t_lctrl, s_lctrl, VK_LMENU.0, 0x38, 0, 1050, false, true,
        );
        (mods, t_lctrl, s_lctrl) = update_phys_mods_state(
            mods, t_lctrl, s_lctrl, VK_LSHIFT.0, 0x2A, 0, 1051, false, true,
        );
        (mods, _, _) = update_phys_mods_state(
            mods,
            t_lctrl,
            s_lctrl,
            VK_LWIN.0,
            0x5B,
            LLKHF_EXTENDED.0,
            1052,
            false,
            true,
        );
        assert_eq!(mods, 0);
    }

    #[test]
    fn altgr_companion_lctrl_does_not_falsely_set_ctrl_while_real_ctrl_alt_does() {
        let (mods, t_lc, s_lc) = update_phys_mods_state(
            0,
            0,
            0,
            VK_LCONTROL.0,
            ALTGR_FAKE_LCTRL_SCAN,
            0,
            5000,
            true,
            false,
        );
        let (mods, t_lc, s_lc) = update_phys_mods_state(
            mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            5000,
            true,
            false,
        );
        let eff_altgr = resolve_effective_mods(
            mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(eff_altgr.alt);
        assert!(!eff_altgr.ctrl);

        let (mods_after, _, _) = update_phys_mods_state(
            mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            5100,
            false,
            true,
        );
        assert_eq!(mods_after, 0);

        let (mods_real, t_lc2, s_lc2) =
            update_phys_mods_state(0, 0, 0, VK_LCONTROL.0, 0x1D, 0, 6000, true, false);
        let (mods_real, _, _) = update_phys_mods_state(
            mods_real,
            t_lc2,
            s_lc2,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            6500,
            true,
            false,
        );
        let eff_real = resolve_effective_mods(
            mods_real,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(eff_real.alt);
        assert!(eff_real.ctrl);
    }

    #[test]
    fn held_alt_repeated_tab_and_stale_ctrl_heal_never_leak_to_windows_alt_tab() {
        let (mut mods, mut t_lc, mut s_lc) =
            update_phys_mods_state(0, 0, 0, VK_LMENU.0, 0x38, 0, 1000, true, false);
        let eff1 = resolve_effective_mods(
            mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let d1 = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff1, true, true, false, false, false, false,
        );
        assert_eq!(
            d1,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );

        (mods, t_lc, s_lc) = update_phys_mods_state(
            mods,
            t_lc,
            s_lc,
            VK_LMENU.0,
            0x38,
            LLKHF_INJECTED.0,
            1010,
            false,
            true,
        );
        assert_ne!(mods & PHYS_MOD_LALT, 0);

        let eff2 = resolve_effective_mods(mods, 0, WM_KEYDOWN, false, false, false, false, false);
        assert!(eff2.alt);
        let d2 = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff2, true, true, false, false, true, false,
        );
        assert_eq!(
            d2,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );
        let d2_up = decide_quick_switch_hook_action(
            VK_TAB.0, false, true, eff2, true, true, false, false, true, false,
        );
        assert_eq!(d2_up, HookQsDecision::SwallowOnly);

        let eff2_rev = resolve_effective_mods(
            mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            true,
            false,
        );
        let d2_rev = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff2_rev, true, true, false, true, true, false,
        );
        assert_eq!(
            d2_rev,
            HookQsDecision::AltTabStep {
                reverse: true,
                same_app: false,
            }
        );

        let (stale_mods, t_lc_stale, _) =
            update_phys_mods_state(mods, t_lc, s_lc, VK_LCONTROL.0, 0x1D, 0, 2000, true, false);
        let fresh_kept = heal_stale_phys_mods(
            stale_mods, 2030, 1000, 0, t_lc_stale, 0, 0, 0, true, false, false, false, false,
            false, true,
        );
        assert_ne!(fresh_kept & PHYS_MOD_LCTRL, 0);

        let healed = heal_stale_phys_mods(
            stale_mods, 2100, 1000, 0, t_lc_stale, 0, 0, 0, true, false, false, false, false,
            false, true,
        );
        assert_eq!(healed & PHYS_MOD_LCTRL, 0);
        assert_ne!(healed & PHYS_MOD_LALT, 0);

        let stale_ralt_mods = PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL;
        let healed_ralt = heal_stale_phys_mods(
            stale_ralt_mods,
            3100,
            0,
            3000,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        assert_eq!(healed_ralt & (PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL), 0);

        let active_lalt_protected = heal_stale_phys_mods(
            PHYS_MOD_LALT,
            3100,
            3000,
            0,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        assert_ne!(active_lalt_protected & PHYS_MOD_LALT, 0);

        let eff_healed = resolve_effective_mods(
            healed,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        assert!(eff_healed.alt && !eff_healed.ctrl);
        let d3 = decide_quick_switch_hook_action(
            VK_TAB.0, true, false, eff_healed, true, true, false, false, false, false,
        );
        assert_eq!(
            d3,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );

        let d_alt_space = decide_quick_switch_hook_action(
            VK_SPACE.0, true, false, eff_healed, true, true, false, true, true, false,
        );
        assert_eq!(
            d_alt_space,
            HookQsDecision::QuickSwitchKey {
                vk: VK_SPACE.0,
                mod_mask: 1,
            }
        );

        let d_same_app_ok = decide_quick_switch_hook_action(
            VK_OEM_3.0, true, false, eff_healed, true, true, false, false, false, false,
        );
        assert_eq!(
            d_same_app_ok,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: true,
            }
        );
        let d_same_app_jis_yield = decide_quick_switch_hook_action(
            VK_OEM_3.0, true, false, eff_healed, true, true, true, false, false, false,
        );
        assert_eq!(d_same_app_jis_yield, HookQsDecision::PassThrough);

        let eff_ctrl_alt = EffectiveMods {
            alt: true,
            ctrl: true,
            shift: false,
            win: false,
        };
        assert_eq!(
            decide_quick_switch_hook_action(
                VK_TAB.0,
                true,
                false,
                eff_ctrl_alt,
                true,
                true,
                false,
                true,
                true,
                false
            ),
            HookQsDecision::PassThrough
        );
        let eff_win_tab = EffectiveMods {
            alt: false,
            ctrl: false,
            shift: false,
            win: true,
        };
        assert_eq!(
            decide_quick_switch_hook_action(
                VK_TAB.0,
                true,
                false,
                eff_win_tab,
                true,
                true,
                false,
                true,
                true,
                false
            ),
            HookQsDecision::PassThrough
        );
    }

    #[test]
    fn test_altgr_15ms_window_and_injected_alt_release_commit_policy() {
        let (m1, t_lc, s_lc) =
            update_phys_mods_state(0, 0, 0, VK_LCONTROL.0, 0x1D, 0, 5000, true, false);
        let (m2, _, _) = update_phys_mods_state(
            m1,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            5010,
            true,
            false,
        );
        assert_ne!(m2 & PHYS_MOD_ALTGR_LCTRL, 0);
        let eff = resolve_effective_mods(
            m2,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            true,
            false,
            false,
            false,
        );
        assert!(eff.alt && !eff.ctrl);

        let (commit_self, _) = should_trigger_alt_release_commit(
            VK_MENU.0,
            true,
            true,
            SYNTHETIC_FG_UNLOCK_EXTRA_TAG,
            0,
            false,
            false,
            true,
            true,
        );
        assert!(!commit_self);

        let (commit_macro, _) = should_trigger_alt_release_commit(
            VK_LMENU.0, true, true, 0, 0, false, false, true, true,
        );
        assert!(commit_macro);

        let (commit_while_phys_held, _) = should_trigger_alt_release_commit(
            VK_LMENU.0,
            true,
            true,
            0,
            PHYS_MOD_LALT,
            true,
            false,
            true,
            true,
        );
        assert!(!commit_while_phys_held);

        let (commit_phys, next_mods) = should_trigger_alt_release_commit(
            VK_LMENU.0,
            true,
            false,
            0,
            PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL,
            false,
            false,
            false,
            true,
        );
        assert!(commit_phys);
        assert_eq!(
            next_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL),
            0
        );
    }

    #[test]
    fn hook_diag_ring_packs_and_formats_key_decisions() {
        record_hook_diag(
            VK_TAB.0,
            WM_SYSKEYDOWN,
            LLKHF_ALTDOWN.0,
            PHYS_MOD_LALT,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            true,
            true,
            2,
            12345,
        );
        let summary = format_recent_hook_diag(4);
        assert!(summary.contains("vk=0x09/SKD"), "unexpected diag: {summary}");
        assert!(summary.contains("-> STEP"), "unexpected diag: {summary}");
    }

    #[test]
    fn alt_menu_suppress_mask_guard_skips_shell_staging_and_active_sessions() {
        assert!(should_send_alt_menu_suppress_mask(false, true, "Notepad"));
        assert!(should_send_alt_menu_suppress_mask(
            false,
            true,
            "Chrome_WidgetWin_1"
        ));
        assert!(!should_send_alt_menu_suppress_mask(true, true, "Notepad"));
        assert!(!should_send_alt_menu_suppress_mask(false, false, "Notepad"));
        assert!(!should_send_alt_menu_suppress_mask(
            false,
            true,
            "ForegroundStaging"
        ));
        assert!(!should_send_alt_menu_suppress_mask(
            false,
            true,
            "MultitaskingViewFrame"
        ));
        assert!(!should_send_alt_menu_suppress_mask(
            false,
            true,
            "XamlExplorerHostIslandWindow"
        ));
    }

    #[test]
    fn issue86_own_synthetic_unlock_fastpath_and_alt_up_fallback_mask_matrix() {
        assert!(is_own_synthetic_unlock_event(
            true,
            SYNTHETIC_FG_UNLOCK_EXTRA_TAG
        ));
        assert!(!is_own_synthetic_unlock_event(
            false,
            SYNTHETIC_FG_UNLOCK_EXTRA_TAG
        ));
        assert!(!is_own_synthetic_unlock_event(true, 0));
        assert!(!is_own_synthetic_unlock_event(true, 0x1234_5678));

        assert!(!should_send_alt_up_fallback_mask(true, false, true));
        assert!(!should_send_alt_up_fallback_mask(true, true, false));
        assert!(should_send_alt_up_fallback_mask(false, true, false));
        assert!(should_send_alt_up_fallback_mask(false, false, true));
        assert!(!should_send_alt_up_fallback_mask(false, false, false));
    }

    #[test]
    fn issue137_fullscreen_muted_sticky_native_alt_tab_never_mid_hijacks_and_resets_on_alt_up() {
        use std::cell::Cell;

        let mut phys_mods = 0u32;
        let mut t_lc = 0u32;
        let mut s_lc = 0u32;
        let mut native_session = NativeAltTabSessionState::default();

        let prev = phys_mods;
        (phys_mods, t_lc, s_lc) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 1000, true, false);
        native_session = reconcile_native_alt_tab_session_before_dispatch(
            native_session,
            VK_LMENU.0,
            true,
            false,
            prev,
            phys_mods,
            LLKHF_ALTDOWN.0,
            true,
            false,
            true,
            1000,
        );
        let eff_alt_down = resolve_effective_mods(
            phys_mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let step_alt = evaluate_quick_switch_hook_step(
            VK_LMENU.0,
            true,
            false,
            eff_alt_down,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1000,
            || false,
        );
        assert_eq!(step_alt.decision, HookQsDecision::PassThrough);
        assert!(!step_alt.native_session.active);
        native_session = step_alt.native_session;

        let step_tab1 = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_alt_down,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1020,
            || false,
        );
        assert_eq!(step_tab1.decision, HookQsDecision::PassThrough);
        assert!(step_tab1.yielded_to_native_switcher);
        assert!(step_tab1.native_session.active);
        assert_eq!(step_tab1.native_session.last_active_time_ms, 1020);
        native_session = step_tab1.native_session;

        let probe_calls = Cell::new(0u32);
        let step_tab2 = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_alt_down,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1100,
            || {
                probe_calls.set(probe_calls.get() + 1);
                false
            },
        );
        assert_eq!(step_tab2.decision, HookQsDecision::PassThrough);
        assert!(step_tab2.yielded_to_native_switcher);
        assert!(step_tab2.native_session.active);
        assert_eq!(probe_calls.get(), 0);
        native_session = step_tab2.native_session;

        let prev_rep = phys_mods;
        (phys_mods, t_lc, s_lc) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 1650, true, false);
        native_session = reconcile_native_alt_tab_session_before_dispatch(
            native_session,
            VK_LMENU.0,
            true,
            false,
            prev_rep,
            phys_mods,
            LLKHF_ALTDOWN.0,
            true,
            false,
            true,
            1650,
        );
        assert!(native_session.active);

        let eff_shift_alt = resolve_effective_mods(
            phys_mods | PHYS_MOD_LSHIFT,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            true,
            false,
        );
        let step_tab3 = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_shift_alt,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1720,
            || false,
        );
        assert_eq!(step_tab3.decision, HookQsDecision::PassThrough);
        assert!(step_tab3.yielded_to_native_switcher);
        assert!(step_tab3.native_session.active);
        native_session = step_tab3.native_session;

        let step_grave = evaluate_quick_switch_hook_step(
            VK_OEM_3.0,
            true,
            false,
            eff_alt_down,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1760,
            || false,
        );
        assert_eq!(step_grave.decision, HookQsDecision::PassThrough);
        assert!(step_grave.yielded_to_native_switcher);
        assert!(step_grave.native_session.active);
        native_session = step_grave.native_session;

        (phys_mods, t_lc, s_lc) = update_phys_mods_state(
            phys_mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            1780,
            true,
            false,
        );
        (phys_mods, t_lc, s_lc) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 1790, false, true);
        assert!(!should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0, true, false, 0, phys_mods, false, true,
        ));
        let eff_ralt_only = resolve_effective_mods(
            phys_mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let step_tab_ralt_held = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_ralt_only,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            1800,
            || false,
        );
        assert_eq!(step_tab_ralt_held.decision, HookQsDecision::PassThrough);
        assert!(step_tab_ralt_held.native_session.active);
        (phys_mods, t_lc, s_lc) = update_phys_mods_state(
            phys_mods,
            t_lc,
            s_lc,
            VK_RMENU.0,
            0x38,
            LLKHF_EXTENDED.0,
            1820,
            false,
            true,
        );
        assert!(should_reset_native_alt_tab_session_on_alt_up(
            VK_RMENU.0, true, false, 0, phys_mods, false, false,
        ));
        native_session = NativeAltTabSessionState::default();

        (phys_mods, _, _) =
            update_phys_mods_state(phys_mods, t_lc, s_lc, VK_LMENU.0, 0x38, 0, 2500, true, false);
        let eff_desktop = resolve_effective_mods(
            phys_mods,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            true,
            false,
            false,
            false,
            false,
        );
        let step_desktop = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_desktop,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            native_session,
            2520,
            || false,
        );
        assert_eq!(
            step_desktop.decision,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );
        assert!(!step_desktop.native_session.active);
        assert!(!step_desktop.yielded_to_native_switcher);
    }

    #[test]
    fn issue137_native_task_switcher_foreground_guard_blocks_takeover_and_locks_session() {
        use std::cell::Cell;

        let eff_alt = EffectiveMods {
            alt: true,
            ctrl: false,
            shift: false,
            win: false,
        };

        for (cls, proc_opt) in [
            ("MultitaskingViewFrame", Some("explorer.exe")),
            ("TaskSwitcherWnd", Some("explorer.exe")),
            ("TaskSwitcherOverlayWnd", None),
            ("ForegroundStaging", Some("explorer.exe")),
            ("XamlExplorerHostIslandWindow", Some("explorer.exe")),
        ] {
            let step1 = evaluate_quick_switch_hook_step(
                VK_TAB.0,
                true,
                false,
                eff_alt,
                false,
                true,
                true,
                false,
                false,
                false,
                false,
                NativeAltTabSessionState::default(),
                3000,
                || is_windows_native_task_switcher_window(cls, proc_opt),
            );
            assert_eq!(
                step1.decision,
                HookQsDecision::PassThrough,
                "class '{cls}' must block Quick Switch takeover"
            );
            assert!(step1.yielded_to_native_switcher);
            assert!(step1.native_session.active);

            let second_probe = Cell::new(0u32);
            let step2 = evaluate_quick_switch_hook_step(
                VK_TAB.0,
                true,
                false,
                eff_alt,
                false,
                true,
                true,
                false,
                false,
                false,
                false,
                step1.native_session,
                3080,
                || {
                    second_probe.set(second_probe.get() + 1);
                    false
                },
            );
            assert_eq!(step2.decision, HookQsDecision::PassThrough);
            assert!(step2.native_session.active);
            assert_eq!(second_probe.get(), 0);
        }

        let step_same_app = evaluate_quick_switch_hook_step(
            VK_OEM_3.0,
            true,
            false,
            eff_alt,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            NativeAltTabSessionState::default(),
            3200,
            || {
                is_windows_native_task_switcher_window(
                    "XamlExplorerHostIslandWindow",
                    Some("explorer.exe"),
                )
            },
        );
        assert_eq!(step_same_app.decision, HookQsDecision::PassThrough);
        assert!(step_same_app.native_session.active);

        let hot_probe_calls = Cell::new(0u32);
        let eff_plain = EffectiveMods {
            alt: false,
            ctrl: false,
            shift: false,
            win: false,
        };
        let _ = evaluate_quick_switch_hook_step(
            0x41,
            true,
            false,
            eff_plain,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            NativeAltTabSessionState::default(),
            3300,
            || {
                hot_probe_calls.set(hot_probe_calls.get() + 1);
                true
            },
        );
        let step_qs_active = evaluate_quick_switch_hook_step(
            VK_TAB.0,
            true,
            false,
            eff_alt,
            false,
            true,
            true,
            false,
            true,
            true,
            false,
            NativeAltTabSessionState::default(),
            3320,
            || {
                hot_probe_calls.set(hot_probe_calls.get() + 1);
                true
            },
        );
        assert_eq!(
            step_qs_active.decision,
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: false,
            }
        );
        assert_eq!(hot_probe_calls.get(), 0);
    }

    #[test]
    fn issue137_native_alt_tab_session_self_heals_after_lost_alt_up_and_supports_macro_release() {
        let locked = NativeAltTabSessionState {
            active: true,
            last_active_time_ms: 4000,
        };

        let kept_within_grace = reconcile_native_alt_tab_session_before_dispatch(
            locked,
            0x41,
            true,
            false,
            0,
            0,
            0,
            false,
            false,
            false,
            4000 + NATIVE_ALT_TAB_STALE_HEAL_MS,
        );
        assert!(kept_within_grace.active);

        let healed_stale = reconcile_native_alt_tab_session_before_dispatch(
            locked,
            0x41,
            true,
            false,
            0,
            0,
            0,
            false,
            false,
            false,
            4000 + NATIVE_ALT_TAB_STALE_HEAL_MS + 1,
        );
        assert!(!healed_stale.active);

        let healed_new_alt_edge = reconcile_native_alt_tab_session_before_dispatch(
            locked,
            VK_LMENU.0,
            true,
            false,
            0,
            PHYS_MOD_LALT,
            LLKHF_ALTDOWN.0,
            true,
            false,
            true,
            4050,
        );
        assert!(!healed_new_alt_edge.active);

        assert!(should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0, true, true, 0, 0, false, false,
        ));
        assert!(!should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0,
            true,
            true,
            SYNTHETIC_FG_UNLOCK_EXTRA_TAG,
            0,
            false,
            false,
        ));
        assert!(!should_reset_native_alt_tab_session_on_alt_up(
            VK_LMENU.0,
            true,
            true,
            0,
            PHYS_MOD_LALT,
            true,
            false,
        ));

        record_hook_diag(
            VK_TAB.0,
            WM_SYSKEYDOWN,
            LLKHF_ALTDOWN.0,
            PHYS_MOD_LALT,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            7,
            45678,
        );
        let diag = format_recent_hook_diag(4);
        assert!(diag.contains("-> NAT_TAB"), "unexpected diag: {diag}");
    }

    #[test]
    fn dynamic_same_app_hotkey_parsing_and_matching_respects_config_and_disable() {
        assert_eq!(
            parse_same_app_hotkey("Alt+`"),
            Some((VK_OEM_3.0, SAME_APP_MOD_ALT))
        );
        assert_eq!(
            parse_same_app_hotkey("Ctrl+Alt+`"),
            Some((VK_OEM_3.0, SAME_APP_MOD_CTRL | SAME_APP_MOD_ALT))
        );
        assert_eq!(
            parse_same_app_hotkey("Alt+F1"),
            Some((0x70, SAME_APP_MOD_ALT))
        );
        assert_eq!(parse_same_app_hotkey("F8"), Some((0x77, 0)));
        assert_eq!(parse_same_app_hotkey(""), None);
        assert_eq!(parse_same_app_hotkey("   "), None);
        assert_eq!(parse_same_app_hotkey("A"), None);

        let (vk, mods_mask) = parse_same_app_hotkey("Ctrl+Alt+`").unwrap();
        let alt_only = EffectiveMods {
            alt: true,
            ctrl: false,
            shift: false,
            win: false,
        };
        let ctrl_alt = EffectiveMods {
            alt: true,
            ctrl: true,
            shift: false,
            win: false,
        };
        let ctrl_alt_shift = EffectiveMods {
            alt: true,
            ctrl: true,
            shift: true,
            win: false,
        };

        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, alt_only, true, true, vk, mods_mask, false, false, false,
                false
            ),
            HookQsDecision::PassThrough
        );
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, ctrl_alt, true, true, vk, mods_mask, true, false, false,
                false
            ),
            HookQsDecision::AltTabStep {
                reverse: false,
                same_app: true
            }
        );
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0,
                true,
                false,
                ctrl_alt_shift,
                true,
                true,
                vk,
                mods_mask,
                false,
                false,
                false,
                false
            ),
            HookQsDecision::AltTabStep {
                reverse: true,
                same_app: true
            }
        );

        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3.0, true, false, alt_only, true, true, 0, 0, false, false, false, false
            ),
            HookQsDecision::PassThrough
        );
    }

    #[test]
    fn active_qs_alt_session_heals_stale_phys_alt_after_250ms_and_f10_syskeydown_never_sets_alt() {
        let within_250 = heal_stale_phys_mods(
            PHYS_MOD_LALT,
            3250,
            3000,
            0,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        assert_ne!(within_250 & PHYS_MOD_LALT, 0);
        assert!(!should_force_end_stale_qs_alt_session(
            true,
            PHYS_MOD_LALT,
            within_250,
            false,
            false,
            3250,
            3000,
            0,
            3000,
        ));

        let healed_251 = heal_stale_phys_mods(
            PHYS_MOD_LALT | PHYS_MOD_RALT,
            3251,
            3000,
            3000,
            0,
            0,
            0,
            0,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        assert_eq!(healed_251 & (PHYS_MOD_LALT | PHYS_MOD_RALT), 0);
        assert!(should_force_end_stale_qs_alt_session(
            true,
            PHYS_MOD_LALT | PHYS_MOD_RALT,
            healed_251,
            false,
            false,
            3251,
            3000,
            3000,
            3000,
        ));

        let eff_f10_down =
            resolve_effective_mods(0, 0, WM_SYSKEYDOWN, false, false, false, false, false);
        assert!(
            !eff_f10_down.alt,
            "WM_SYSKEYDOWN without LLKHF_ALTDOWN (e.g. F10) must not set alt=true"
        );
        let eff_f10_up =
            resolve_effective_mods(0, 0, WM_SYSKEYUP, false, false, false, false, false);
        assert!(
            !eff_f10_up.alt,
            "WM_SYSKEYUP without LLKHF_ALTDOWN must not set alt=true"
        );

        let eff_real_alt = resolve_effective_mods(
            0,
            LLKHF_ALTDOWN.0,
            WM_SYSKEYDOWN,
            false,
            false,
            false,
            false,
            false,
        );
        assert!(eff_real_alt.alt);
    }

    #[test]
    fn should_intercept_snap_wheel_enforces_all_safety_guards() {
        assert_eq!(
            should_intercept_snap_wheel(true, true, true, false, true, -120),
            Some(1)
        );
        assert_eq!(
            should_intercept_snap_wheel(true, true, true, false, true, 120),
            Some(-1)
        );
        assert_eq!(
            should_intercept_snap_wheel(true, true, true, false, true, 0),
            None
        );

        assert_eq!(
            should_intercept_snap_wheel(false, true, true, false, false, -120),
            None
        );
        assert_eq!(
            should_intercept_snap_wheel(true, false, true, false, false, -120),
            None
        );
        assert_eq!(
            should_intercept_snap_wheel(true, true, false, false, false, -120),
            None
        );
        assert_eq!(
            should_intercept_snap_wheel(true, true, true, true, true, -120),
            None
        );
        assert_eq!(
            should_intercept_snap_wheel(true, true, true, true, false, -120),
            Some(1)
        );
    }

    #[test]
    fn load_config_for_one_shot_capture_prefers_explicit_and_sibling_runtime_config() {
        let base = std::env::temp_dir().join(format!("t3k_wk_capture_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let runtime_cfg_path = base.join("window_kit_runtime.json");
        std::fs::write(
            &runtime_cfg_path,
            r#"{"enabled":true,"features":{"snapZones":true},"snapZones":{"activeLayoutId":"template_grid","scrollWheelSwitchLayout":false}}"#,
        )
        .unwrap();
        let explicit_cfg_path = base.join("explicit.json");
        std::fs::write(
            &explicit_cfg_path,
            r#"{"enabled":true,"features":{"snapZones":false},"snapZones":{"activeLayoutId":"template_columns"}}"#,
        )
        .unwrap();
        let out_path = base.join("wk_capture_out.json");

        let c1 = load_config_for_one_shot_capture(Some(&explicit_cfg_path), &out_path);
        assert!(!c1.features.snap_zones);
        assert_eq!(c1.snap_zones.active_layout_id, "template_columns");

        let c2 = load_config_for_one_shot_capture(None, &out_path);
        assert!(c2.features.snap_zones);
        assert_eq!(c2.snap_zones.active_layout_id, "template_grid");
        assert!(!c2.snap_zones.scroll_wheel_switch_layout);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn alt_drag_bypasses_tools3000_interactive_overlays() {
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_CaptureOverlay"
        ));
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_ScrollCaptureOverlay"
        ));
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_PinWindow"
        ));
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_PinZoomStage"
        ));
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_SpotlightOverlay"
        ));
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_ScreenAnnotatorOverlay"
        ));
        assert!(is_tools3000_interactive_overlay_class(
            "Tools3000_CollageEditor"
        ));
        assert!(!is_tools3000_interactive_overlay_class("Notepad"));
        assert!(!is_tools3000_interactive_overlay_class("CabinetWClass"));
    }

    #[test]
    fn opacity_wheel_bypasses_tools3000_pin_and_interactive_overlays() {
        assert!(should_intercept_opacity_wheel(
            true,
            WM_MOUSEWHEEL,
            true,
            false
        ));
        assert!(!should_intercept_opacity_wheel(
            true,
            WM_MOUSEWHEEL,
            true,
            true
        ));
        assert!(!should_intercept_opacity_wheel(
            false,
            WM_MOUSEWHEEL,
            true,
            false
        ));
        assert!(!should_intercept_opacity_wheel(
            true,
            WM_LBUTTONDOWN,
            true,
            false
        ));
        assert!(!should_intercept_opacity_wheel(
            true,
            WM_MOUSEWHEEL,
            false,
            false
        ));
        assert!(should_arm_alt_menu_mask_on_overlay_wheel(
            true,
            WM_MOUSEWHEEL,
            true
        ));
        assert!(!should_arm_alt_menu_mask_on_overlay_wheel(
            true,
            WM_MOUSEWHEEL,
            false
        ));
        assert!(!should_arm_alt_menu_mask_on_overlay_wheel(
            false,
            WM_MOUSEWHEEL,
            true
        ));
    }
