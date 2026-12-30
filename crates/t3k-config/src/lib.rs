//! `t3k-config` — Tools3000 统一配置存储、热备自愈持久化、脏域同步桥与微引导状态层。

pub mod constants;
pub mod domain_sync;
pub mod dpapi;
pub mod micro_guide;
pub mod migration;
pub mod persistence;
pub mod policy;
pub mod rollback;
pub mod store;

pub use constants::{
    DEFAULT_LOG_LEVEL, DEFAULT_LOG_LEVEL_STR, DEFAULT_LOG_RETENTION_DAYS,
    GENERAL_LOG_LEVEL_POINTER, GENERAL_LOG_RETENTION_DAYS_POINTER,
};
pub use domain_sync::{
    ConfigDomainSyncBridge, DOMAIN_PREFIX_TABLE, map_config_key_to_sync_domain,
};
pub use dpapi::{is_dpapi_protected, protect_secret_value, unprotect_secret_value};
pub use micro_guide::{
    MicroGuideRecord, config_path_for_tip, is_valid_tip_id, mark_dismissed, mark_graduated,
    read_record, record_use, record_use_default, reset_all, reset_tip, should_show,
    should_show_default,
};
pub use migration::{
    FeatureSwitchSnapshot, R31_MIGRATED_SWITCH_POINTERS, migrate_legacy_feature_switches,
};
pub use persistence::{
    LoadOutcome, PersistedConfigManager, config_backup_path, dirty_debounce_for_path,
    validate_transfer_path,
};
pub use policy::{
    ClipboardDlpPolicy, ConfigWriteError, PolicyOverrideEngine, airgap_mode_pointer,
    clipboard_dlp_pointers, normalize_policy_pointer,
};
pub use rollback::{
    L2PatchOutcome, RollbackSnapshotInfo, compute_merge_patch_diff,
    list_rollback_snapshots_in_dir, load_rollback_snapshot, parse_rollback_seq,
    write_rollback_snapshot,
};
pub use store::{
    ConfigCallbackId, ConfigStore, apply_rfc7396_merge_patch, merge_patch_would_change,
};
