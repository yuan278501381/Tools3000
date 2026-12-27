// ─────────────────────────────────────────────────────────────────────────────
// win32_host_tests.rs — win32_host 单元与源码不变量回归测试
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

#[test]
fn auto_heal_triggers_only_when_button_released_and_grab_leaked() {
    assert!(should_auto_heal_pointer_grab_on_mousemove(false, false, true, false));
    assert!(!should_auto_heal_pointer_grab_on_mousemove(true, true, true, false));
    assert!(!should_auto_heal_pointer_grab_on_mousemove(false, true, true, false));
    assert!(!should_auto_heal_pointer_grab_on_mousemove(false, false, false, false));
    assert!(!should_auto_heal_pointer_grab_on_mousemove(false, false, true, true));
}

#[test]
fn closed_grab_cursor_never_locks_outside_active_sizemove_drag() {
    assert!(should_force_closed_grab_cursor(true, true, true));
    assert!(!should_force_closed_grab_cursor(true, false, true));
    assert!(!should_force_closed_grab_cursor(true, true, false));
    assert!(!should_force_closed_grab_cursor(false, true, true));
}

#[test]
fn window_activated_suppressed_while_in_no_activate_mode() {
    // 仅在真正交互激活（active=true 且已退出无焦点悬浮态 no_activate_mode=false）时才上报 windowActivated
    assert!(should_emit_window_activated(true, false));
    // winit::show() 在无焦点悬浮态触发的瞬态 WM_ACTIVATE(WA_ACTIVE) 必须被精准拦截
    assert!(!should_emit_window_activated(true, true));
    // 失活事件不走 windowActivated 分支
    assert!(!should_emit_window_activated(false, false));
    assert!(!should_emit_window_activated(false, true));
}

#[test]
fn client_lparam_roundtrips_negative_offscreen_coordinates() {
    let lp = make_client_lparam(-10000, -10000);
    let x = (lp.0 as u16) as i16;
    let y = ((lp.0 >> 16) as u16) as i16;
    assert_eq!(x, -10000);
    assert_eq!(y, -10000);
}

#[test]
fn frameless_style_sanitizer_strips_caption_while_preserving_resize_and_max() {
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_CLIPSIBLINGS, WS_EX_ACCEPTFILES, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SIZEBOX,
        WS_VISIBLE,
    };
    let winit_default = WS_CAPTION.0
        | WS_BORDER.0
        | WS_DLGFRAME.0
        | WS_SYSMENU.0
        | WS_CLIPSIBLINGS.0
        | WS_SIZEBOX.0
        | WS_MAXIMIZEBOX.0
        | WS_MINIMIZEBOX.0
        | WS_VISIBLE.0;
    let clean = strip_frameless_caption_style(winit_default);
    assert_eq!(clean & WS_CAPTION.0, 0);
    assert_eq!(clean & WS_BORDER.0, 0);
    assert_eq!(clean & WS_DLGFRAME.0, 0);
    assert_eq!(clean & WS_SYSMENU.0, 0);
    assert_ne!(clean & WS_SIZEBOX.0, 0);
    assert_ne!(clean & WS_MAXIMIZEBOX.0, 0);
    assert_ne!(clean & WS_MINIMIZEBOX.0, 0);
    assert_ne!(clean & WS_CLIPSIBLINGS.0, 0);
    assert_ne!(clean & WS_VISIBLE.0, 0);

    let winit_ex = WS_EX_WINDOWEDGE.0
        | WS_EX_DLGMODALFRAME.0
        | WS_EX_CLIENTEDGE.0
        | WS_EX_TOOLWINDOW.0
        | WS_EX_NOACTIVATE.0
        | WS_EX_TOPMOST.0
        | WS_EX_ACCEPTFILES.0;
    let clean_ex = strip_frameless_ex_style(winit_ex);
    assert_eq!(clean_ex & WS_EX_WINDOWEDGE.0, 0);
    assert_eq!(clean_ex & WS_EX_DLGMODALFRAME.0, 0);
    assert_eq!(clean_ex & WS_EX_CLIENTEDGE.0, 0);
    assert_ne!(clean_ex & WS_EX_TOOLWINDOW.0, 0);
    assert_ne!(clean_ex & WS_EX_NOACTIVATE.0, 0);
    assert_ne!(clean_ex & WS_EX_TOPMOST.0, 0);
    assert_ne!(clean_ex & WS_EX_ACCEPTFILES.0, 0);

    let runtime_src = include_str!("ui_runtime.rs");
    assert!(
        runtime_src.contains("with_undecorated_shadow(win32_host::should_use_win11_hardware_corners())"),
        "clipboard_ui must disable winit undecorated_shadow on Win10/Server/RDP to eliminate 1px top blue bar"
    );
}

#[test]
fn slint_ui_enforces_frameless_pointer_and_flickable_contracts() {
    let slint_src = include_str!("../ui/clipboard.slint");
    assert!(
        slint_src.contains("resize-border-width: 0px;"),
        "ClipboardPopupWindow must disable winit built-in resize-border-width to prevent cursor/grab deadlock"
    );
    let flickable_count = slint_src.matches("Flickable {").count();
    let drag_pan_disabled_count = slint_src.matches("mouse-drag-pan-enabled: false;").count();
    assert!(flickable_count >= 7, "expected at least 7 Flickable blocks");
    assert_eq!(
        flickable_count, drag_pan_disabled_count,
        "every desktop Flickable must explicitly set mouse-drag-pan-enabled: false"
    );
    let drag_strip_count = slint_src.matches("WindowDragStrip {").count();
    assert!(
        drag_strip_count >= 5,
        "header, filter bar (outer+inner Flickable), and group bar (outer+inner Flickable) must all wire WindowDragStrip"
    );
}

#[test]
fn create_window_hints_guard_preserves_initial_rect_and_restores_previous() {
    assert_eq!(current_create_hints(), None);
    {
        let _g1 = WindowCreateHintsGuard::enter(true, Some((1616, 594, 1283, 956)));
        let h1 = current_create_hints().expect("outer hints");
        assert!(!h1.active);
        assert!(h1.skip_taskbar);
        assert_eq!(h1.initial_rect, Some((1616, 594, 1283, 956)));
        {
            let _g2 = WindowCreateHintsGuard::enter(false, None);
            let h2 = current_create_hints().expect("inner hints");
            assert!(h2.active);
            assert_eq!(h2.initial_rect, None);
        }
        assert_eq!(current_create_hints(), Some(h1));
    }
    assert_eq!(current_create_hints(), None);
}

#[test]
fn icons_use_official_lucide_svg_without_unscaled_path_stroke_inflation() {
    let icons_slint = include_str!("../ui/icons.slint");
    assert!(
        !icons_slint.contains("Path {"),
        "VectorIcon must not use Slint Path with unscaled stroke-width (causes 14px file-text/palette icons to clump)"
    );
    assert!(
        icons_slint.contains("colorize: root.icon-color;"),
        "VectorIcon must render official Lucide SVGs with Image.colorize for theme/accent tinting"
    );
    let icons_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui").join("icons");
    for required in [
        "file-text.svg",
        "palette.svg",
        "image.svg",
        "folder-open.svg",
        "languages.svg",
        "locate-fixed.svg",
        "pin-off.svg",
        "rows-2.svg",
        "rows-3.svg",
        "rows-4.svg",
        "panel-right.svg",
        "panel-right-close.svg",
        "layout-list.svg",
        "pencil.svg",
        "file-pen-line.svg",
    ] {
        let p = icons_dir.join(required);
        let svg = std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("missing official Lucide SVG {}: {}", p.display(), e));
        assert!(svg.contains("viewBox=\"0 0 24 24\""), "{required} missing 24x24 viewBox");
        assert!(svg.contains("stroke-width=\"2\""), "{required} must preserve Lucide 2px viewBox stroke");
        assert!(!svg.contains("currentColor"), "{required} must use #000000 for deterministic Image.colorize");
    }
}

#[test]
fn theme_background_colorref_matches_tokens_bgr_order() {
    // Dark #111216 -> R=0x11, G=0x12, B=0x16 -> BGR 0x00161211
    assert_eq!(theme_background_colorref(true), 0x0016_1211);
    // Light #FAFAFA -> R=0xFA, G=0xFA, B=0xFA -> BGR 0x00FAFAFA
    assert_eq!(theme_background_colorref(false), 0x00FA_FAFA);
}

#[test]
fn cold_start_render_and_focus_ring_contracts_hold() {
    let runtime_src = include_str!("ui_runtime.rs");
    assert!(
        runtime_src.contains("attrs.with_transparent(false)"),
        "clipboard window must disable winit default transparent DWM blur-behind to prevent cold-start GDI alpha punch-through"
    );
    assert!(
        runtime_src.contains("COLD_FONT_FIRST_FRAME_WAIT_MS"),
        "cold start must perform bounded font prefetch convergence before creating the first window"
    );
    assert!(
        runtime_src.contains("request_full_window_redraw"),
        "show and late font/theme updates must trigger full-window repaint to bypass softbuffer stale partial age"
    );

    let components_src = include_str!("../ui/components.slint");
    assert!(
        components_src.contains("export component FocusRingFrame"),
        "shared concentric FocusRingFrame primitive must exist in components.slint"
    );

    let clipboard_src = include_str!("../ui/clipboard.slint");
    assert!(
        clipboard_src.matches("FocusRingFrame {").count() >= 3,
        "search bar, new-group input, and rename-group input must all use FocusRingFrame"
    );

    let detail_src = include_str!("../ui/detail_pane.slint");
    assert!(
        detail_src.contains("FocusRingFrame {"),
        "detail inline editor container must use FocusRingFrame"
    );

    let list_src = include_str!("../ui/list_pane.slint");
    assert!(
        list_src.contains("parent.width - 14px"),
        "ClipListCard must reserve a 14px gutter so the ListView scrollbar never overlaps the selected card border"
    );
    assert!(
        list_src.contains("card-inline-action"),
        "ClipListCard must expose inline quick action buttons (copy, pinImage, pin, delete)"
    );
    assert!(
        clipboard_src.contains("clear-history-clicked"),
        "ClipboardPopupWindow header must expose two-step clear unpinned history action"
    );
    assert!(
        runtime_src.contains("unregister_winit_raw_input_devices"),
        "Slint event loop must remove winit Raw Input registrations to prevent host WH_KEYBOARD_LL interference"
    );
}

#[test]
fn raw_input_remove_descriptor_targets_generic_mouse_and_keyboard_with_null_hwnd() {
    let devs = build_winit_raw_input_remove_devices();
    assert_eq!(devs.len(), 2);
    assert_eq!(devs[0].usUsagePage, 0x01);
    assert_eq!(devs[0].usUsage, 0x02);
    assert_eq!(devs[0].dwFlags, RIDEV_REMOVE);
    assert!(devs[0].hwndTarget.0.is_null());

    assert_eq!(devs[1].usUsagePage, 0x01);
    assert_eq!(devs[1].usUsage, 0x06);
    assert_eq!(devs[1].dwFlags, RIDEV_REMOVE);
    assert!(devs[1].hwndTarget.0.is_null());
}

#[test]
fn min_window_width_allows_compact_narrow_mode_and_preview_toggle() {
    assert_eq!(MIN_WINDOW_WIDTH_DIP, 380);
    assert_eq!(MIN_WINDOW_HEIGHT_DIP, 360);
    let slint_src = include_str!("../ui/clipboard.slint");
    assert!(
        slint_src.contains("effective-show-preview"),
        "ClipboardPopupWindow must drive preview visibility through effective-show-preview"
    );
    assert!(
        slint_src.contains("toggle-preview-pane"),
        "ClipboardPopupWindow header must expose explicit preview toggle button"
    );
    assert!(
        slint_src.contains("toggle-minimal-mode"),
        "ClipboardPopupWindow header must expose one-click minimal mode button"
    );
    let return_pos = slint_src
        .find("if (ev.text == Key.Return)")
        .expect("Key.Return handler missing in clipboard.slint");
    let search_reject_pos = slint_src
        .find("if (search-input.has-focus)")
        .expect("search-input focus guard missing in clipboard.slint");
    assert!(
        return_pos < search_reject_pos,
        "Key.Return (including Shift+Enter) must be handled before search-input.has-focus rejects it"
    );
}

#[test]
fn win32_hardware_vk_shortcut_resolver_supports_main_numpad_and_ime_safe_combos() {
    assert_eq!(resolve_win32_shortcut_command(0x31, false, true, false, false), Some(("AltDigit", 1)));
    assert_eq!(resolve_win32_shortcut_command(0x39, false, true, true, false), Some(("AltDigit", 9)));
    assert_eq!(resolve_win32_shortcut_command(0x61, false, true, false, false), Some(("AltDigit", 1)));
    assert_eq!(resolve_win32_shortcut_command(0x69, false, true, true, false), Some(("AltDigit", 9)));
    assert_eq!(resolve_win32_shortcut_command(0x46, true, false, false, false), Some(("FocusSearch", 0)));
    assert_eq!(resolve_win32_shortcut_command(0x50, true, false, false, false), Some(("TogglePin", 0)));
    assert_eq!(resolve_win32_shortcut_command(0x71, false, false, false, false), Some(("EditNote", 0)));
    assert_eq!(resolve_win32_shortcut_command(0x71, true, false, false, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x71, false, true, false, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x71, false, false, true, false), None);
    // Ctrl+Alt+1 (AltGr) 或 Win+键不得误触发
    assert_eq!(resolve_win32_shortcut_command(0x31, true, true, false, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x31, false, true, false, true), None);
    assert_eq!(resolve_win32_shortcut_command(0x46, true, false, true, false), None);
}

#[test]
fn win32_group_nav_resolver_covers_arrows_chords_rocker_gestures_and_exclusions() {
    // 裸方向键（标记 is_bare_arrow = true，供焦点安全策略判定）
    assert_eq!(resolve_win32_group_nav_command(0x25, false, false, false, false), Some((-1, true)));
    assert_eq!(resolve_win32_group_nav_command(0x27, false, false, false, false), Some((1, true)));
    // Ctrl+Left/Right 与 Alt+Left/Right（鼠标摇杆经典导航流，is_bare_arrow = false）
    assert_eq!(resolve_win32_group_nav_command(0x25, true, false, false, false), Some((-1, false)));
    assert_eq!(resolve_win32_group_nav_command(0x27, true, false, false, false), Some((1, false)));
    assert_eq!(resolve_win32_group_nav_command(0x25, false, true, false, false), Some((-1, false)));
    assert_eq!(resolve_win32_group_nav_command(0x27, false, true, false, false), Some((1, false)));
    // Ctrl+Tab / Ctrl+Shift+Tab（鼠标摇杆多标签切换流）
    assert_eq!(resolve_win32_group_nav_command(0x09, true, false, false, false), Some((1, false)));
    assert_eq!(resolve_win32_group_nav_command(0x09, true, false, true, false), Some((-1, false)));
    // 严格屏蔽：Shift+方向选字、Ctrl+Shift+方向、AltGr(Ctrl+Alt)、Win组合、裸Tab、Alt+Tab
    assert_eq!(resolve_win32_group_nav_command(0x25, false, false, true, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x27, true, false, true, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x25, true, true, false, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x25, false, false, false, true), None);
    assert_eq!(resolve_win32_group_nav_command(0x09, false, false, false, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x09, false, false, true, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x09, false, true, false, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x09, true, true, false, false), None);
    assert_eq!(resolve_win32_group_nav_command(0x09, true, false, false, true), None);

    // WPARAM 位编码往返校验
    for &(step, bare) in &[(-1, true), (1, true), (-1, false), (1, false)] {
        assert_eq!(unpack_group_nav_wparam(pack_group_nav_wparam(step, bare)), (step, bare));
    }
}

#[test]
fn slint_ui_enforces_minimal_mode_group_bar_and_multi_channel_group_switching_contracts() {
    let slint_src = include_str!("../ui/clipboard.slint");
    // Issue #256: 分组栏显隐由 show-group-bar 统一驱动，绝不得再被 !root.minimal-mode 粗暴屏蔽
    assert!(
        slint_src.contains("property <bool> show-group-bar: root.groups.length > 0 || root.creating-group || root.active-group-id != \"\";"),
        "show-group-bar must be the single source of truth for group bar visibility"
    );
    assert!(
        slint_src.contains("if root.show-group-bar : group-bar := Rectangle"),
        "group bar must render via show-group-bar in both normal and minimal modes"
    );
    assert!(
        !slint_src.contains("if !root.minimal-mode && (root.groups.length > 0"),
        "minimal-mode must not blindly hide the group bar when groups exist"
    );
    // 键盘切组通道必须位于 is-typing-in-editor 保护之后、search-input.has-focus 一刀切拦截之前
    let editor_pos = slint_src
        .find("if (root.is-typing-in-editor)")
        .expect("is-typing-in-editor guard missing");
    let group_nav_pos = slint_src
        .find("GroupPrev")
        .expect("GroupPrev command dispatch missing");
    let search_reject_pos = slint_src
        .find("if (search-input.has-focus)")
        .expect("search-input.has-focus guard missing");
    assert!(
        editor_pos < group_nav_pos && group_nav_pos < search_reject_pos,
        "group switching keys must sit after is-typing-in-editor and before search-input.has-focus catch-all reject"
    );
    assert!(slint_src.contains("Key.LeftArrow") && slint_src.contains("Key.RightArrow"));
    assert!(slint_src.contains("Key.Tab") && slint_src.contains("Key.Backtab"));
    assert!(slint_src.contains("group-bar-wheel-scroll"));
    assert!(slint_src.contains("out property <bool> search-input-focused: search-input.has-focus;"));
}

#[test]
fn scoped_local_hide_guard_suppresses_spurious_window_deactivated_and_restores_nested_state() {
    // 常规用户切走焦点（未处于主动本地隐藏期）必须正常上报 windowDeactivated
    assert!(should_emit_window_deactivated(false, false));
    assert!(!should_emit_window_deactivated(true, false));
    // 主动本地隐藏（如获焦态 Enter 粘贴）必须抑制伪 windowDeactivated 抢跑
    assert!(!should_emit_window_deactivated(false, true));
    assert!(!should_emit_window_deactivated(true, true));

    // 校验 RAII 嵌套进入与退出确定性还原原值，绝不永久泄漏抑制态
    CLIP_SUPPRESS_DEACTIVATE_NOTIFY.store(false, Ordering::Release);
    assert!(!CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire));
    {
        let _outer = ScopedLocalHideGuard::enter();
        assert!(CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire));
        assert!(!should_emit_window_deactivated(
            false,
            CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire)
        ));
        {
            let _inner = ScopedLocalHideGuard::enter();
            assert!(CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire));
        }
        // 内层退出后仍由外层保持抑制
        assert!(CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire));
    }
    // 外层退出后完全恢复 false
    assert!(!CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire));
    assert!(should_emit_window_deactivated(
        false,
        CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire)
    ));
}

#[test]
fn wheel_lparam_unpack_and_client_rect_check_handle_negative_multi_monitor_coords() {
    let lp_neg = make_client_lparam(-1280, -360);
    assert_eq!(unpack_signed_lparam_point(lp_neg), (-1280, -360));

    let lp_pos = make_client_lparam(1920, 1080);
    assert_eq!(unpack_signed_lparam_point(lp_pos), (1920, 1080));

    let rc = RECT { left: 0, top: 0, right: 760, bottom: 560 };
    assert!(client_point_inside_rect(0, 0, &rc));
    assert!(client_point_inside_rect(759, 559, &rc));
    assert!(!client_point_inside_rect(-1, 100, &rc));
    assert!(!client_point_inside_rect(760, 100, &rc));
    assert!(!client_point_inside_rect(100, 560, &rc));
}

#[test]
fn hover_wheel_cursor_sync_and_modern_three_state_scrollbar_contracts_hold() {
    let host_src = include_str!("win32_host.rs");
    assert!(
        host_src.contains("WM_MOUSEWHEEL | WM_MOUSEHWHEEL =>"),
        "clip_subclass_proc must intercept WM_MOUSEWHEEL/WM_MOUSEHWHEEL to sync real cursor position before winit dispatches to Slint"
    );
    assert!(
        host_src.contains("sync_cursor_before_wheel(hwnd, wparam, lparam)"),
        "wheel handler must sync client cursor coordinates so first-detent hover scrolling never drops"
    );

    let runtime_src = include_str!("ui_runtime.rs");
    assert!(
        runtime_src.contains("schedule_pointer_grab_reset(hwnd, true)"),
        "show_window must rehover client pointer after showing so cursor_pos never stays stuck at (-10000,-10000)"
    );

    let list_src = include_str!("../ui/list_pane.slint");
    assert!(
        list_src.contains("list-view := Flickable") && !list_src.contains("list-view := ListView"),
        "ClipListPane must use Route-B Flickable modulo-pinned virtual slot pool instead of Slint ListView"
    );
    assert!(
        list_src.contains("for slot-idx in 48 : ClipListCard")
            && list_src.contains("mod(slot-idx - mod(root.pool-start, 48) + 48, 48)")
            && list_src.contains("!root.is-scrolling")
            && list_src.contains("root.items.length == 0 || idx <= 0")
            && list_src.contains("list-view.height <= root.row-h"),
        "ClipListPane must keep 48 modulo-pinned slots, scroll-freeze hover guard, and cold-start scroll-to-row(0) top-alignment guard"
    );
    assert!(
        list_src.contains("list-scrollbar := Rectangle"),
        "ClipListPane must render dedicated modern three-state list-scrollbar"
    );
    assert!(
        list_src.contains("max(36px,"),
        "custom scrollbar thumb must enforce >= 36px minimum height for long history lists"
    );
    assert!(
        list_src.contains("self.expanded ? 8px : 5px"),
        "custom scrollbar must expand smoothly from 5px resting indicator to 8px hover/drag bar"
    );
    assert!(
        list_src.contains("ThemeTokens.is-rtl ? 4px : 10px"),
        "ListView must keep a 4px breathing gap from the middle split-pane col-resize handle"
    );
}

#[test]
fn enter_fallback_policy_and_key_resolver_guard_paste_shift_editors_modals_and_ime() {
    // 1. 硬件 VK_RETURN 候选解析：仅裸 Enter 与 Shift+Enter 生效，Ctrl/Alt/Win 组合与其他键严格屏蔽
    assert_eq!(resolve_win32_enter_fallback_key(VK_RETURN.0, false, false, false, false), Some(false));
    assert_eq!(resolve_win32_enter_fallback_key(VK_RETURN.0, false, false, true, false), Some(true));
    assert_eq!(resolve_win32_enter_fallback_key(VK_RETURN.0, true, false, false, false), None);
    assert_eq!(resolve_win32_enter_fallback_key(VK_RETURN.0, true, false, true, false), None);
    assert_eq!(resolve_win32_enter_fallback_key(VK_RETURN.0, false, true, false, false), None);
    assert_eq!(resolve_win32_enter_fallback_key(VK_RETURN.0, false, false, false, true), None);
    assert_eq!(resolve_win32_enter_fallback_key(VK_ESCAPE.0, false, false, false, false), None);

    // 2. 正常可见、非组字、Slint 未消费且无任何编辑/弹窗态 -> 允许兜底粘贴（覆盖普通 Enter 与 Shift+Enter）
    assert!(should_dispatch_enter_fallback(true, false, false, false, false, false, false, false));

    // 3. 窗口隐藏 / 真实 IME 组字 / Slint 已消费（绝对防双重粘贴）-> 一律阻断
    assert!(!should_dispatch_enter_fallback(false, false, false, false, false, false, false, false));
    assert!(!should_dispatch_enter_fallback(true, true, false, false, false, false, false, false));
    assert!(!should_dispatch_enter_fallback(true, false, true, false, false, false, false, false));

    // 4. 任一编辑态或浮层模态开启 -> 严格屏蔽，绝不误触发粘贴
    assert!(!should_dispatch_enter_fallback(true, false, false, true, false, false, false, false));
    assert!(!should_dispatch_enter_fallback(true, false, false, false, true, false, false, false));
    assert!(!should_dispatch_enter_fallback(true, false, false, false, false, true, false, false));
    assert!(!should_dispatch_enter_fallback(true, false, false, false, false, false, true, false));
    assert!(!should_dispatch_enter_fallback(true, false, false, false, false, false, false, true));

    // 5. 列表激活下标安全夹紧：非空列表越界自动钳位到有效项，绝不静默丢弃回车粘贴
    assert_eq!(crate::ui_runtime::resolve_clamped_active_index(0, 0), None);
    assert_eq!(crate::ui_runtime::resolve_clamped_active_index(3, 0), None);
    assert_eq!(crate::ui_runtime::resolve_clamped_active_index(0, 1), Some(0));
    assert_eq!(crate::ui_runtime::resolve_clamped_active_index(5, 1), Some(0));
    assert_eq!(crate::ui_runtime::resolve_clamped_active_index(2, 5), Some(2));
    assert_eq!(crate::ui_runtime::resolve_clamped_active_index(9, 5), Some(4));

    // 6. IME 组字态自愈验证：卡死 true 时遇到无真实组字/无效句柄可自动复位为 false
    CLIP_IME_COMPOSING.store(true, Ordering::Release);
    assert!(!reconcile_ime_composing_state(HWND(std::ptr::null_mut())));
    assert!(!is_ime_composing());

    // 7. 回归契约核验：Win32 兜底消息、IME 实查自愈、Slint 消费标记与 Key.Return 顺序不变量全量在线
    let host_src = include_str!("win32_host.rs");
    assert!(host_src.contains("WM_CLIP_ENTER_FALLBACK =>"));
    assert!(host_src.contains("reconcile_ime_composing_state(hwnd)"));

    let runtime_src = include_str!("ui_runtime.rs");
    assert!(runtime_src.contains("LocalWin32Event::EnterFallback { shift }"));
    assert!(runtime_src.contains("win32_host::mark_enter_handled_by_slint()"));
    assert!(runtime_src.contains("win32_host::should_dispatch_enter_fallback("));

    let slint_src = include_str!("../ui/clipboard.slint");
    let return_pos = slint_src
        .find("if (ev.text == Key.Return)")
        .expect("Key.Return handler missing in clipboard.slint");
    let search_reject_pos = slint_src
        .find("if (search-input.has-focus)")
        .expect("search-input focus guard missing in clipboard.slint");
    assert!(return_pos < search_reject_pos);
}

#[test]
fn win32_shortcut_resolver_maps_alt_arrow_and_alt_home_for_pin_reorder_without_beep() {
    // Alt+Up / Alt+Down / Alt+Home 映射为置顶调序指令（且排除 Ctrl / Shift / Win 组合）
    assert_eq!(resolve_win32_shortcut_command(0x26, false, true, false, false), Some(("PinMoveUp", 0)));
    assert_eq!(resolve_win32_shortcut_command(0x28, false, true, false, false), Some(("PinMoveDown", 0)));
    assert_eq!(resolve_win32_shortcut_command(0x24, false, true, false, false), Some(("PinMoveTop", 0)));
    // 带 Ctrl / Shift / Win 修饰键时严禁误触置顶调序
    assert_eq!(resolve_win32_shortcut_command(0x26, true, true, false, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x26, false, true, true, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x24, false, true, false, true), None);
    // 裸 Up/Down/Home 不走 shortcut 通道，仍按正常列表导航处理
    assert_eq!(resolve_win32_shortcut_command(0x26, false, false, false, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x28, false, false, false, false), None);
    assert_eq!(resolve_win32_shortcut_command(0x24, false, false, false, false), None);
}

#[test]
fn os_shutdown_messages_bypass_keep_window_shown_and_quit_event_loop() {
    // 1. OS 关机状态标志可正常切换与复位
    set_os_shutdown_in_progress_for_test(false);
    assert!(!is_os_shutdown_in_progress());
    set_os_shutdown_in_progress_for_test(true);
    assert!(is_os_shutdown_in_progress());
    set_os_shutdown_in_progress_for_test(false);

    // 2. 回归契约核验：子类钩子与 Slint 关闭回调必须完整处理 WM_QUERYENDSESSION / WM_ENDSESSION
    let host_src = include_str!("win32_host.rs");
    assert!(
        host_src.contains("WM_QUERYENDSESSION =>"),
        "clip_subclass_proc must explicitly allow WM_QUERYENDSESSION with LRESULT(1)"
    );
    assert!(
        host_src.contains("WM_ENDSESSION =>"),
        "clip_subclass_proc must explicitly handle WM_ENDSESSION to exit on OS shutdown"
    );

    let runtime_src = include_str!("ui_runtime.rs");
    assert!(
        runtime_src.contains("win32_host::is_os_shutdown_in_progress()"),
        "on_close_requested must check is_os_shutdown_in_progress so OS shutdown is never blocked by KeepWindowShown"
    );
    assert!(
        runtime_src.contains("win32_host::set_end_session_sink("),
        "Slint runtime must register end_session_sink to call slint::quit_event_loop on WM_ENDSESSION(TRUE)"
    );
}

#[test]
fn reannotate_entries_and_note_icons_enforce_issue_464_contracts() {
    let icons_src = include_str!("../ui/icons.slint");
    let tokens_src = include_str!("../ui/tokens.slint");
    let detail_src = include_str!("../ui/detail_pane.slint");
    let clipboard_src = include_str!("../ui/clipboard.slint");
    let list_src = include_str!("../ui/list_pane.slint");
    let runtime_src = include_str!("ui_runtime.rs");

    // 1. 图标分化契约：file-pen-line 专用于「编辑备注」全入口，pencil 专用于「重新标注」全入口，零 pen-tool 死代码
    assert!(
        icons_src.contains("out property <image> file-pen-line: @image-url(\"icons/file-pen-line.svg\");"),
        "icons.slint must register Lucide file-pen-line SVG"
    );
    assert!(
        !icons_src.contains("pen-tool"),
        "icons.slint must not keep unused pen-tool icon dead code"
    );
    assert!(
        !std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("ui")
            .join("icons")
            .join("pen-tool.svg")
            .exists(),
        "unused ui/icons/pen-tool.svg must not exist"
    );

    // 2. 编辑备注全入口使用 LucideIcons.file-pen-line
    assert!(
        clipboard_src.contains(
            "{ id: \"editNote\", label: I18nStrings.action-edit-note, icon: LucideIcons.file-pen-line, danger: false, show: !root.trash-mode, enabled: true }"
        ),
        "context menu editNote must use LucideIcons.file-pen-line"
    );
    assert!(
        detail_src.contains("icon-source: LucideIcons.file-pen-line;"),
        "detail pane note capsule must use LucideIcons.file-pen-line"
    );
    assert!(
        list_src.contains("icon-source: LucideIcons.file-pen-line;"),
        "list card note badge must use LucideIcons.file-pen-line"
    );

    // 3. 重新标注三入口（详情预览栏 / 条目右键菜单 / 卡片悬停操作条）统一使用 LucideIcons.pencil 并复用单一事实源文案与动作
    assert!(
        tokens_src.contains("in-out property <string> action-reannotate: \"Re-annotate\";"),
        "I18nStrings must expose action-reannotate for inline tooltip"
    );
    assert!(
        clipboard_src.contains("in-out property <bool> ctx-menu-is-image: false;"),
        "ClipboardPopupWindow must expose ctx-menu-is-image for context menu gating"
    );
    let pin_screen_ctx = clipboard_src
        .find("{ id: \"pinScreen\"")
        .expect("pinScreen context entry missing");
    let reannotate_ctx = clipboard_src
        .find("{ id: \"reannotate\", label: root.detail-reannotate-image-label, icon: LucideIcons.pencil, danger: false, show: !root.trash-mode && root.ctx-menu-is-image, enabled: true }")
        .expect("reannotate context entry missing or mismatched");
    let queue_ctx = clipboard_src
        .find("{ id: \"queue\"")
        .expect("queue context entry missing");
    assert!(
        pin_screen_ctx < reannotate_ctx && reannotate_ctx < queue_ctx,
        "reannotate context menu entry must sit immediately below pinScreen"
    );

    let detail_reannotate_pos = detail_src
        .find("label: root.reannotate-image-btn-label;")
        .expect("detail pane reannotate button missing");
    let detail_reannotate_snippet =
        &detail_src[detail_reannotate_pos..detail_reannotate_pos + 160.min(detail_src.len() - detail_reannotate_pos)];
    assert!(
        detail_reannotate_snippet.contains("icon-source: LucideIcons.pencil;"),
        "detail pane reannotate button must retain LucideIcons.pencil"
    );

    assert!(
        list_src.contains("property <bool> can-reannotate: !root.trash-mode && !root.is-compact && root.item.kind == \"image\";")
            && list_src.contains("root.card-inline-action(root.item.index, \"reannotate\");")
            && list_src.contains("self.has-hover ? I18nStrings.action-reannotate : \"\"")
            && list_src.contains("|| act-reannotate-ta.has-hover"),
        "list card inline actions bar must wire can-reannotate (non-compact image only), hover guard, tooltip, and reannotate action"
    );

    assert!(
        runtime_src.contains("w.set_ctx_menu_is_image(is_image);")
            && runtime_src.contains("tr.set_action_reannotate(reannotate_label.clone());")
            && runtime_src.contains("\"reannotate\" => reannotate_image_for_row(idx),")
            && runtime_src.matches("emit_edit_image_action(id)").count() >= 2,
        "ui_runtime.rs must wire ctx_menu_is_image, action_reannotate i18n, and shared emit_edit_image_action across all 3 entries"
    );
}

#[test]
fn native_drag_and_pointer_reset_force_hide_hover_preview_and_verify_cursor_bounds() {
    let runtime_src = include_str!("ui_runtime.rs");
    assert!(
        runtime_src.contains("fn force_hide_hover_preview_now(arm_post_drag_suppress: bool)"),
        "ui_runtime.rs must define force_hide_hover_preview_now to unconditionally notify host hide across drag boundaries"
    );
    assert!(
        runtime_src.matches("force_hide_hover_preview_now(true)").count() >= 3,
        "card_drag_start, native_drag_trigger_sink, and finish_drag_ui_state must all invoke force_hide_hover_preview_now(true)"
    );
    let grab_cancel_pos = runtime_src
        .find("LocalWin32Event::PointerGrabCancel => {")
        .expect("PointerGrabCancel branch missing");
    let grab_cancel_snippet = &runtime_src[grab_cancel_pos..(grab_cancel_pos + 600).min(runtime_src.len())];
    let hide_pos = grab_cancel_snippet
        .find("force_hide_hover_preview_now(false);")
        .expect("PointerGrabCancel must invoke force_hide_hover_preview_now(false)");
    let exit_pos = grab_cancel_snippet
        .find("PointerExited")
        .expect("PointerGrabCancel must dispatch PointerExited");
    assert!(
        hide_pos < exit_pos,
        "PointerGrabCancel must clear hover preview state and notify host hide before dispatching PointerExited"
    );
    assert!(
        runtime_src.contains("is_cursor_inside_popup_window()"),
        "card_hover_changed and its open_timer must verify live Win32 cursor bounds inside clipboard popup window"
    );
    assert!(
        !is_cursor_inside_client_area(HWND(std::ptr::null_mut())),
        "null HWND must never report cursor inside client area"
    );
}
