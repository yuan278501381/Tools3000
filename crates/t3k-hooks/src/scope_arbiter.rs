//! 全仓 10 作用域快捷键分层与互斥矩阵单一事实源 (`ShortcutScopeArbiter`)。
//!
//! 严格对齐底层物理隔离（CaptureModal 挂起非录屏全局热键、RemoteForeground 挂起全部全局热键、
//! ScrollModal 高优钩子拦截等），彻底杜绝功能内局部快捷键被无关全局热键误报冲突。

use serde::{Deserialize, Serialize};

/// 全仓 10 维快捷键作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ShortcutScope {
    /// 全局常驻热键（非模态/非远控前台时生效）。
    Global = 0,
    /// 录屏控制热键 (`scope="recording"`，截屏模态期间保持武装)。
    RecordingActive = 1,
    /// 文件对话框助手作用域 (`scope="dialog"`，仅对话框前台生效)。
    DialogModal = 2,
    /// 截屏覆盖层模态（底层物理挂起非录屏全局热键）。
    CaptureModal = 3,
    /// 多区拼图模态（同 CaptureOverlay 物理隔离）。
    CollageModal = 4,
    /// 滚动长截图模态（高优先级钩子截断，优先于全局热键）。
    ScrollModal = 5,
    /// 远控增强急救热键（仅远控窗前台生效，此时已物理挂起全部全局热键）。
    RemoteForeground = 6,
    /// 搜索窗内上下文键（如 `previewShortcut`）。
    SearchWindow = 7,
    /// 桌面贴图获焦局部键。
    PinWindow = 8,
    /// 屏幕画布局部键。
    ScreenAnnotator = 9,
}

impl ShortcutScope {
    /// 全量 10 作用域枚举切片（用于穷举矩阵验证与诊断）。
    pub const ALL: [Self; 10] = [
        Self::Global,
        Self::RecordingActive,
        Self::DialogModal,
        Self::CaptureModal,
        Self::CollageModal,
        Self::ScrollModal,
        Self::RemoteForeground,
        Self::SearchWindow,
        Self::PinWindow,
        Self::ScreenAnnotator,
    ];
}

/// 唯一权威快捷键作用域互斥仲裁器。
pub struct ShortcutScopeArbiter;

impl ShortcutScopeArbiter {
    /// 将 `HotkeyManager` 内部作用域字符串标签映射为标准 `ShortcutScope`。
    pub fn from_hotkey_manager_scope(tag: &str) -> ShortcutScope {
        match tag {
            "recording" => ShortcutScope::RecordingActive,
            "dialog" => ShortcutScope::DialogModal,
            _ => ShortcutScope::Global,
        }
    }

    /// 唯一权威 10x10 作用域互斥矩阵：返回 `true` 表示两个作用域在运行期可安全共存（绑定同键绝不冲突）。
    pub const fn scopes_can_coexist(a: ShortcutScope, b: ShortcutScope) -> bool {
        if (a as u8) == (b as u8) {
            return false; // 同作用域内永远互斥
        }
        let (lo, hi) = if (a as u8) < (b as u8) {
            (a, b)
        } else {
            (b, a)
        };

        match lo {
            ShortcutScope::Global => {
                !matches!(
                    hi,
                    ShortcutScope::RecordingActive | ShortcutScope::DialogModal
                )
            }
            ShortcutScope::RecordingActive => {
                // 录屏期间用户可呼出截图/拼图覆盖层，底层刻意不挂起 RecordingActive，故真实并发、必须判冲突
                !matches!(hi, ShortcutScope::CaptureModal | ShortcutScope::CollageModal)
            }
            ShortcutScope::DialogModal
            | ShortcutScope::CaptureModal
            | ShortcutScope::CollageModal
            | ShortcutScope::ScrollModal
            | ShortcutScope::RemoteForeground
            | ShortcutScope::SearchWindow
            | ShortcutScope::PinWindow
            | ShortcutScope::ScreenAnnotator => true,
        }
    }

    /// 判定在绑定候选作用域时，是否需要对 `HotkeyManager` 中的某条已注册热键做冲突拦截。
    pub fn should_check_against_hotkey_manager_entry(
        candidate_scope: ShortcutScope,
        registered_scope_tag: &str,
        feature_enabled: bool,
        armed: bool,
    ) -> bool {
        if !feature_enabled {
            return false;
        }
        let reg_scope = Self::from_hotkey_manager_scope(registered_scope_tag);
        if Self::scopes_can_coexist(candidate_scope, reg_scope) {
            return false;
        }
        if matches!(
            candidate_scope,
            ShortcutScope::CaptureModal | ShortcutScope::CollageModal
        ) {
            return reg_scope == ShortcutScope::RecordingActive;
        }
        armed
            || reg_scope == ShortcutScope::DialogModal
            || reg_scope == ShortcutScope::RecordingActive
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_matrix_is_symmetric_and_irreflexive() {
        for &a in &ShortcutScope::ALL {
            assert!(!ShortcutScopeArbiter::scopes_can_coexist(a, a));
            for &b in &ShortcutScope::ALL {
                assert_eq!(
                    ShortcutScopeArbiter::scopes_can_coexist(a, b),
                    ShortcutScopeArbiter::scopes_can_coexist(b, a),
                    "asymmetric pair: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn scope_matrix_matches_physical_isolation_contracts() {
        // 截屏模态内局部快捷键（如 F3）与全局热键共存，不误报冲突
        assert!(ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::Global,
            ShortcutScope::CaptureModal
        ));
        assert!(ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::Global,
            ShortcutScope::RemoteForeground
        ));
        assert!(ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::Global,
            ShortcutScope::SearchWindow
        ));
        // Global 与 RecordingActive / DialogModal 仍互斥
        assert!(!ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::Global,
            ShortcutScope::RecordingActive
        ));
        assert!(!ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::Global,
            ShortcutScope::DialogModal
        ));
        // RecordingActive 与 CaptureModal / CollageModal 真实并发互斥
        assert!(!ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::RecordingActive,
            ShortcutScope::CaptureModal
        ));
        assert!(!ShortcutScopeArbiter::scopes_can_coexist(
            ShortcutScope::RecordingActive,
            ShortcutScope::CollageModal
        ));
        // 录屏期间未武装的 recording 热键进入截屏校验时仍需预警
        assert!(
            ShortcutScopeArbiter::should_check_against_hotkey_manager_entry(
                ShortcutScope::CaptureModal,
                "recording",
                true,
                false
            )
        );
        // 功能禁用时不拦截
        assert!(
            !ShortcutScopeArbiter::should_check_against_hotkey_manager_entry(
                ShortcutScope::CaptureModal,
                "recording",
                false,
                true
            )
        );
    }
}
