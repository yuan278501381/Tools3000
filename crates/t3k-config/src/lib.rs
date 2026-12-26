//! `t3k-config` — Tools3000 统一配置存储、热备自愈持久化、脏域同步桥与微引导状态层。

pub mod constants;
pub mod domain_sync;
pub mod micro_guide;
pub mod persistence;
pub mod store;

pub use domain_sync::{
    ConfigDomainSyncBridge, DOMAIN_PREFIX_TABLE, map_config_key_to_sync_domain,
};
pub use micro_guide::{
    MicroGuideRecord, config_path_for_tip, is_valid_tip_id, mark_dismissed, mark_graduated,
    read_record, record_use, record_use_default, reset_all, reset_tip, should_show,
    should_show_default,
};
pub use persistence::{
    LoadOutcome, PersistedConfigManager, config_backup_path, dirty_debounce_for_path,
    validate_transfer_path,
};
pub use store::{
    ConfigCallbackId, ConfigStore, apply_rfc7396_merge_patch, merge_patch_would_change,
};
