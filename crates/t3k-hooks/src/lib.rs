//! `t3k-hooks` — Tools3000 系统输入钩子、热键期望状态对账、冲突溯源、64B 共享输入一致性、
//! 无锁鼠标流、摇晃寻光标与远控策略引擎。
//!
//! 严格遵守全部历史防回退不变量：
//! - 热路径零堆分配、零 `trimWorkingSet`；
//! - 原生兼容 Windows x64 与 ARM64；
//! - 64B `SharedInputCoherenceBlock` 与 `Tools3000_WindowKit.exe` 100% 二进制对齐。

pub mod arbitrator;
pub mod coherence;
pub mod conflict_advisor;
pub mod constants;
pub mod hotkey_manager;
pub mod keyboard_hook;
pub mod mouse_hook;
pub mod mouse_stream;
pub mod policy;
pub mod remote_master;
pub mod scope_arbiter;
pub mod shake_detector;
pub mod spsc;
pub mod tsf_ime;

pub use arbitrator::{
    FixedVkTtlTable, InputArbitrator, KeyboardSlotDispatchResult, KeyboardSlotHandler,
    KeyboardSlotKind, MouseSlotDispatchResult, MouseSlotHandler, MouseSlotKind,
    RawInputStreamSinkFn, input_context_bits,
};
pub use coherence::{
    SharedInputCoherence, SharedInputCoherenceBlock, mapping_name_for_host_pid,
};
pub use constants::{
    EXTENDED_NAMED_HOTKEY_NAMES, HOTKEY_DIALOG_INLINE_SEARCH, HOTKEY_DIALOG_QUICK_JUMP,
    HOTKEY_PREFIX_QUICK_REGION, HOTKEY_PREFIX_WINDOWKIT, HOTKEY_PREFIX_WORKFLOW,
    HOTKEY_QUICK_TRANSLATE_ZH_CONVERT, HOTKEY_SCREEN_ANNOTATOR, HotkeyFeatureGroup,
    NAMED_GLOBAL_HOTKEY_CATALOG, NamedHotkeySpec,
};
pub use conflict_advisor::{
    APP_FINGERPRINTS, AppFingerprintEntry, HotkeyConflictAdvice, SYSTEM_RESERVED_FINGERPRINTS,
    SystemReservedFingerprintEntry, diagnose_external_conflict, diagnose_external_conflict_default,
    infer_suspected_occupant, infer_suspected_occupant_live, snapshot_running_process_names_lower,
    suggest_conflict_free_alternatives,
};
pub use hotkey_manager::{
    HotkeyConflictInfo, HotkeyEntrySnapshot, HotkeyManager, HotkeyReconcileSummary,
    OsHotkeyBackend, Win32HotkeyBackend, hotkey_feature_group_for_name,
    resolve_r31_feature_switches_from_config,
};
pub use keyboard_hook::{
    DoubleTapModifier, HookHealthStatus, HookHealthTracker, HookHotkeyCallback,
    HookLatencySeverity, HotkeyPauseAggregator, HotkeyPauseState, KeyboardDispatchOutcome,
    KeyboardHookEngine, KeyboardHookEvent, KeyboardSyntheticClass, ModifierDoubleTapDetector,
    NativeCaptureCallback, RemapperInterceptor, RemoteMasterInterceptor, classify_hook_latency,
    classify_keyboard_extra_info, collapse_physical_mod_bits,
    compute_stale_physical_mod_bits_to_heal, evaluate_external_trigger_health,
    evaluate_external_trigger_health_default, evaluate_focus_restore_health,
    is_consumed_context_vk_alive, is_consumed_text_expander_vk_alive,
    is_internal_synthetic_keyboard_extra_info, is_remapper_output_extra_info,
    is_tools3000_capture_process_name, physical_bit_for_vk, resolve_effective_modifier_mask,
    should_auto_heal_stale_pressed_hook_vk, suppress_alt_menu_activation, suppress_win_start_menu,
};
pub use mouse_hook::{
    DedicatedInputHookThread, InjectedMousePolicy, MouseHookEngine, MouseHookEvent,
    MouseInterceptorFn, is_internal_synthetic_mouse_extra_info, is_virtual_machine_bios_strings,
    probe_virtual_machine_guest_from_registry, should_accept_injected_mouse_event_pure,
};
pub use mouse_stream::{
    MouseStreamCore, MouseStreamPoint, MouseStreamThrottle, MouseWakeCallback,
    ScopedMouseSubscriber,
};
pub use policy::{
    CAPTURE_FAMILY_HOTKEY_NAMES, FullscreenSuspendScope, HotkeyArmScope, HotkeyDef,
    HotkeyDesiredBindInput, HotkeySafetyLevel, ModKey, SearchPreviewDecisionContext,
    SearchPreviewKeyDecision, can_fallback_to_hook, can_use_force_hook_override,
    classify_hotkey_safety, hotkey_arm_scope_for_name, hotkey_is_any_suspended,
    hotkey_looks_externally_conflicted, hotkey_should_be_armed, hotkey_should_be_bound,
    is_capture_family_hotkey_name, is_clipboard_history_hotkey_name, is_dangerous_shift_chord,
    is_editor_command_palette_chord, is_mainstream_app_conflict_chord,
    is_oem_punctuation_virtual_key, is_process_excluded, is_reserved_or_unassigned_virtual_key,
    is_safe_hotkey_chord, is_safe_standalone_virtual_key, is_single_function_key,
    is_system_reserved_space_hotkey, is_valid_hotkey_main_virtual_key, matches_packed_hotkey,
    matches_physical_mod_side_bits, next_hotkey_reconcile_backoff_ms, normalize_mod_side_mask,
    normalize_process_name, pack_atomic_hotkey, resolve_effective_search_preview_shortcut,
    resolve_search_preview_key_decision, should_consume_contextual_pin_paste,
    should_migrate_legacy_search_preview_shortcut, should_native_capture_hotkey_down,
    should_prefer_force_hook_binding, should_suspend_entry_for_fullscreen,
    should_suspend_hotkey_during_capture_modal, unpack_atomic_hotkey,
};
pub use remote_master::{
    DEFAULT_REMOTE_TARGET_CLASSES, DEFAULT_REMOTE_TARGET_PROCESSES, EMERGENCY_FLUSH_MODIFIERS,
    EmergencyFlushItem, EmergencyMouseButton, ImeLayoutBackend, ParsedEmergencyShortcut,
    RemoteClientClassification, RemoteForegroundTransition, RemoteImeCapturedSnapshot,
    RemoteImeWork, RemoteKeyEvalContext, RemoteMasterEngine, RemoteMasterSettings,
    RemoteTunnelKeyAction, RemoteWindowProbe, Win32ImeLayoutBackend, build_emergency_flush_inputs,
    build_emergency_flush_plan, execute_remote_ime_work, is_hwnd_cloaked,
    is_raw_input_remote_client, is_remote_process_or_class,
    is_window_cloaked_or_off_current_desktop, is_wslg_proxy_process_or_window, make_key_lparam,
    parse_emergency_shortcut, post_key_to_remote_target,
};
pub use tsf_ime::TsfInputProfile;
pub use scope_arbiter::{ShortcutScope, ShortcutScopeArbiter};
pub use shake_detector::{MouseShakeConfig, MouseShakeDetector};
pub use spsc::SpscRingBuffer;
