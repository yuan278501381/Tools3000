//! `t3k-isolation` — Tools3000 同机双仓隔离与单机多用户/多并发 RDP 安全地基。
//!
//! 基于微软官方 **`windows 0.101.0`** 与 **`windows-version 0.101.0`**，零重型 DLL 预载，
//! 同时兼容 x64 与 ARM64 Windows 10 / Windows 11 / Windows Server 2019+。

pub mod constants;
pub mod namespace;
pub mod privilege;
pub mod sddl;
pub mod session;

pub use namespace::{RuntimeNamespace, detect_portable_data_dir, is_path_within_root, sanitize_namespace_prefix};
pub use privilege::{
    DemotedMediumToken, PrivilegeLevel, ProcessPrivilegeProbe, TokenIntegrityLevel,
    UipiHintThrottle, build_medium_il_demoted_token, detect_uipi_interception_for_pid,
    is_uipi_blocked, probe_current_process_privilege, query_current_process_integrity_level,
    query_process_integrity_level, query_token_integrity_level, query_token_ui_access,
};
pub use sddl::{build_current_user_pipe_sddl, compact_sid_tag, is_valid_windows_sid};
pub use session::{HostOsSnapshot, SessionIdentity, probe_current_session_identity, query_current_process_user_sid};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use crate::constants::{DEV_NAMESPACE_PREFIX, FALLBACK_PIPE_SDDL, MEDIUM_IL_SACL_SUFFIX};

    use super::*;

    #[test]
    fn default_dev_namespace_isolates_from_prod() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        assert_eq!(ns.prefix, DEV_NAMESPACE_PREFIX);
        assert!(!ns.allow_scm_service);
        assert_eq!(
            ns.single_instance_mutex("Main"),
            r"Local\Tools3000RustDev_Main_SingleInstance_Mutex"
        );
        assert!(
            ns.single_instance_mutex("Main").starts_with(r"Local\"),
            "single instance mutex must stay in Local\\ session namespace for multi-user support"
        );
    }

    #[test]
    fn custom_env_override_and_sanitization() {
        let map: HashMap<&str, &str> = HashMap::from([
            ("TOOLS3000_RUNTIME_NS", "Tools3000_QA-01"),
            ("TOOLS3000_DATA_DIR", r"C:\repo\Tools3000Rust\.sandbox\appdata"),
            ("TOOLS3000_ALLOW_SCM_SERVICE", "0"),
        ]);
        let ns = RuntimeNamespace::from_lookup(|k| map.get(k).map(|v| (*v).to_string()));
        assert_eq!(ns.prefix, "Tools3000_QA-01");
        assert!(!ns.allow_scm_service);
        assert_eq!(
            ns.resolve_data_dir(Path::new(r"C:\app"), Path::new(r"C:\Users\u\AppData\Roaming")),
            Path::new(r"C:\repo\Tools3000Rust\.sandbox\appdata")
        );

        // 非法路径穿越字符必须被拒绝并安全回退默认值
        assert!(sanitize_namespace_prefix(r"..\Evil").is_none());
        assert!(sanitize_namespace_prefix("bad space").is_none());

        // 即使未显式传 TOOLS3000_ALLOW_SCM_SERVICE，自定义非生产命名空间也必须默认关闭 SCM
        let custom_only: HashMap<&str, &str> =
            HashMap::from([("TOOLS3000_RUNTIME_NS", "Tools3000_IsoOnly")]);
        let ns_iso = RuntimeNamespace::from_lookup(|k| custom_only.get(k).map(|v| (*v).to_string()));
        assert_eq!(ns_iso.prefix, "Tools3000_IsoOnly");
        assert!(!ns_iso.allow_scm_service);
    }

    #[test]
    fn scoped_pipe_separates_multi_user_rdp_sessions() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        let p1 = ns.scoped_pipe_name("gpui", 1, "S-1-5-21-1000-2000-3000-1001");
        let p2 = ns.scoped_pipe_name("gpui", 2, "S-1-5-21-1000-2000-3000-1001");
        let p3 = ns.scoped_pipe_name("gpui", 1, "S-1-5-21-1000-2000-3000-1002");
        assert_ne!(p1, p2);
        assert_ne!(p1, p3);
        assert!(p1.starts_with(r"\\.\pipe\Tools3000RustDev_gpui_s1_u"));
    }

    #[test]
    fn sddl_validates_sid_and_fails_closed_on_injection() {
        let valid = "S-1-5-21-3623811015-3361044348-30300820-1013";
        assert!(is_valid_windows_sid(valid));
        let sddl = build_current_user_pipe_sddl(valid, true);
        assert!(sddl.contains(valid));
        assert!(sddl.ends_with(MEDIUM_IL_SACL_SUFFIX));

        // 任何 SDDL 注入尝试必须强制回退受限默认 SDDL
        assert_eq!(
            build_current_user_pipe_sddl("S-1-5-21-1)(A;;GA;;;WD", true),
            FALLBACK_PIPE_SDDL
        );
        assert_eq!(build_current_user_pipe_sddl("", true), FALLBACK_PIPE_SDDL);
    }

    #[test]
    fn path_within_root_prevents_sibling_prefix_confusion() {
        let root = Path::new(r"C:\repo\Tools3000Rust");
        assert!(is_path_within_root(
            Path::new(r"c:\repo\tools3000rust\target\release\Tools3000.exe"),
            root
        ));
        assert!(is_path_within_root(
            Path::new(r"\\?\C:\repo\Tools3000Rust\build\Tools3000.exe"),
            root
        ));
        // 关键防误杀测试：兄弟仓库 Tools3000 或 Tools3000Rust2 必须严格返回 false
        assert!(!is_path_within_root(
            Path::new(r"C:\repo\Tools3000\build\Release\Tools3000.exe"),
            root
        ));
        assert!(!is_path_within_root(
            Path::new(r"C:\repo\Tools3000Rust2\target\Tools3000.exe"),
            root
        ));
    }

    #[test]
    fn probes_real_windows_session_sid_and_os_version() {
        let id = probe_current_session_identity().expect("real Windows session probe should succeed");
        assert!(id.pid > 0);
        assert!(
            is_valid_windows_sid(&id.user_sid),
            "expected valid Windows user SID format"
        );

        let os = HostOsSnapshot::probe_current();
        assert!(os.major >= 10, "major={}", os.major);
        assert!(os.build >= 17763, "build={}", os.build);
    }

    #[test]
    fn uipi_detection_and_cooldown_throttle_work() {
        assert!(is_uipi_blocked(
            TokenIntegrityLevel::Medium,
            TokenIntegrityLevel::High,
            false
        ));
        assert!(!is_uipi_blocked(
            TokenIntegrityLevel::Medium,
            TokenIntegrityLevel::High,
            true
        ));
        assert!(!is_uipi_blocked(
            TokenIntegrityLevel::Medium,
            TokenIntegrityLevel::Medium,
            false
        ));

        let mut throttle = UipiHintThrottle::default();
        // 首次触发放行
        assert!(throttle.try_acquire_hint(1, r"C:\Windows\System32\Taskmgr.exe", 1_000));
        // 同一 (session_id, exe) 10 分钟内拒绝重复打扰
        assert!(!throttle.try_acquire_hint(1, "taskmgr.exe", 100_000));
        // 不同会话或不同程序放行
        assert!(throttle.try_acquire_hint(2, "taskmgr.exe", 100_000));
        assert!(throttle.try_acquire_hint(1, "regedit.exe", 100_000));
        // 超过 10 分钟冷却后放行
        assert!(throttle.try_acquire_hint(1, "taskmgr.exe", 602_000));
        // 永久关闭后全部静默
        throttle.set_permanently_dismissed(true);
        assert!(!throttle.try_acquire_hint(1, "other.exe", 999_999));
    }

    #[test]
    fn probes_real_integrity_level_and_builds_medium_il_demoted_token() {
        let probe = probe_current_process_privilege().expect("probe privilege");
        assert!(probe.integrity_level >= TokenIntegrityLevel::Low);

        let demoted = build_medium_il_demoted_token().expect("build Medium-IL demoted token");
        let il = demoted.integrity_level().expect("query demoted IL");
        assert!(il.is_medium_or_lower(), "demoted IL must be <= Medium, got {il:?}");
    }
}
