//! 11 维细粒度 Lua 脚本权限位图与会话授权记忆 (`LuaPermission` / `AuthorizationStore`)。
//!
//! 纯 Rust 实现，100% 跨架构 (x64 / ARM64) 兼容。

use std::collections::HashMap;
use std::ops::{BitAnd, BitOr, BitOrAssign};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// 11 维细粒度 Lua 权限位图（1:1 对齐 C++ `LuaPermission`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct LuaPermission(pub u32);

impl LuaPermission {
    pub const NONE: Self = Self(0);
    pub const LOG: Self = Self(1 << 0);
    pub const URL: Self = Self(1 << 1);
    /// 绝对无害的纯净只读子集（不含任何窗口/键鼠/剪贴板/磁盘/网络控制）。
    pub const SAFE: Self = Self(Self::LOG.0 | Self::URL.0);
    pub const WINDOW: Self = Self(1 << 2);
    pub const UI: Self = Self(1 << 3);
    pub const KEYBOARD: Self = Self(1 << 4);
    pub const MOUSE: Self = Self(1 << 5);
    pub const CLIPBOARD: Self = Self(1 << 6);
    pub const SCREEN: Self = Self(1 << 7);
    pub const SHELL: Self = Self(1 << 8);
    pub const FS: Self = Self(1 << 9);
    pub const HTTP: Self = Self(1 << 10);
    /// 标准交互权限集（不含 `Shell` / `Fs` / `Http` 极危能力）。
    pub const STANDARD: Self = Self(
        Self::SAFE.0
            | Self::WINDOW.0
            | Self::UI.0
            | Self::KEYBOARD.0
            | Self::MOUSE.0
            | Self::CLIPBOARD.0
            | Self::SCREEN.0,
    );
    pub const ALL: Self = Self(0xFFFF_FFFF);

    #[inline]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[inline]
    pub const fn has(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for LuaPermission {
    type Output = Self;
    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for LuaPermission {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for LuaPermission {
    type Output = Self;
    #[inline]
    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// 权限位图判定辅助函数。
#[inline]
pub const fn has_permission(set: LuaPermission, required: LuaPermission) -> bool {
    set.has(required)
}

/// 将权限名称数组解析为复合位图（兼容 `"safe"` / `"standard"` / `"all"` 预设）。
pub fn parse_lua_permissions<S: AsRef<str>>(perm_strings: &[S]) -> LuaPermission {
    let mut result = LuaPermission::NONE;
    for raw in perm_strings {
        match raw.as_ref().trim().to_ascii_lowercase().as_str() {
            "log" => result |= LuaPermission::LOG,
            "url" => result |= LuaPermission::URL,
            "window" => result |= LuaPermission::WINDOW,
            "ui" => result |= LuaPermission::UI,
            "keyboard" => result |= LuaPermission::KEYBOARD,
            "mouse" => result |= LuaPermission::MOUSE,
            "clipboard" => result |= LuaPermission::CLIPBOARD,
            "screen" => result |= LuaPermission::SCREEN,
            "shell" => result |= LuaPermission::SHELL,
            "fs" => result |= LuaPermission::FS,
            "http" => result |= LuaPermission::HTTP,
            "safe" => result |= LuaPermission::SAFE,
            "standard" => result |= LuaPermission::STANDARD,
            "all" => result |= LuaPermission::ALL,
            _ => {}
        }
    }
    result
}

/// 将权限位图格式化为标准 11 维权限名称列表（固定规范顺序）。
pub fn format_lua_permissions(perms: LuaPermission) -> Vec<&'static str> {
    const TABLE: [(LuaPermission, &str); 11] = [
        (LuaPermission::LOG, "log"),
        (LuaPermission::URL, "url"),
        (LuaPermission::WINDOW, "window"),
        (LuaPermission::UI, "ui"),
        (LuaPermission::KEYBOARD, "keyboard"),
        (LuaPermission::MOUSE, "mouse"),
        (LuaPermission::CLIPBOARD, "clipboard"),
        (LuaPermission::SCREEN, "screen"),
        (LuaPermission::SHELL, "shell"),
        (LuaPermission::FS, "fs"),
        (LuaPermission::HTTP, "http"),
    ];
    let mut out = Vec::new();
    for (flag, name) in TABLE {
        if perms.has(flag) {
            out.push(name);
        }
    }
    out
}

/// 脚本执行上下文与用户授权请求元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptContext {
    pub script_id: String,
    pub script_name: String,
    pub requested_perms: LuaPermission,
    pub interactive: bool,
}

impl Default for ScriptContext {
    fn default() -> Self {
        Self {
            script_id: String::new(),
            script_name: String::new(),
            requested_perms: LuaPermission::SAFE,
            interactive: true,
        }
    }
}

/// 授权决策结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorizationDecision {
    /// 已获批生效权限集（含 `Safe` 免授权或会话已记忆授权）。
    Granted(LuaPermission),
    /// 交互式授权被用户明确拒绝，应终止执行。
    DeniedByUser,
}

/// 线程安全的会话级脚本授权记忆仓库。
#[derive(Default)]
pub struct AuthorizationStore {
    grants: Mutex<HashMap<String, LuaPermission>>,
}

impl AuthorizationStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_authorized(&self, script_id: &str, required: LuaPermission) -> bool {
        let map = self.grants.lock().unwrap_or_else(|p| p.into_inner());
        map.get(script_id)
            .is_some_and(|granted| granted.has(required))
    }

    pub fn grant(&self, script_id: impl Into<String>, perms: LuaPermission) {
        let mut map = self.grants.lock().unwrap_or_else(|p| p.into_inner());
        let entry = map.entry(script_id.into()).or_insert(LuaPermission::NONE);
        *entry |= perms;
    }

    pub fn revoke(&self, script_id: &str) {
        self.grants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(script_id);
    }

    pub fn revoke_all(&self) {
        self.grants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    /// 执行标准授权决策流：
    /// 1. 仅申请 `None` 或 `Safe` 子集 -> 直接免弹窗返回 `Safe`；
    /// 2. 会话记忆已满足所需权限 -> 直接返回 `requested_perms`；
    /// 3. `interactive == true` -> 回调用户确认，同意后写入会话记忆；拒绝则返回 `DeniedByUser`；
    /// 4. `interactive == false` -> 自动降级回安全只读子集 `Safe`。
    pub fn decide<F>(&self, ctx: &ScriptContext, mut prompt_user: F) -> AuthorizationDecision
    where
        F: FnMut(&ScriptContext) -> bool,
    {
        if ctx.requested_perms.is_empty() || LuaPermission::SAFE.has(ctx.requested_perms) {
            return AuthorizationDecision::Granted(LuaPermission::SAFE);
        }
        if !ctx.script_id.is_empty() && self.is_authorized(&ctx.script_id, ctx.requested_perms) {
            return AuthorizationDecision::Granted(ctx.requested_perms);
        }
        if ctx.interactive {
            if prompt_user(ctx) {
                if !ctx.script_id.is_empty() {
                    self.grant(ctx.script_id.clone(), ctx.requested_perms);
                }
                AuthorizationDecision::Granted(ctx.requested_perms)
            } else {
                AuthorizationDecision::DeniedByUser
            }
        } else {
            AuthorizationDecision::Granted(LuaPermission::SAFE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_bitmap_covers_all_11_dimensions_and_presets() {
        assert_eq!(format_lua_permissions(LuaPermission::ALL).len(), 11);
        assert_eq!(format_lua_permissions(LuaPermission::SAFE), vec!["log", "url"]);
        assert_eq!(
            format_lua_permissions(LuaPermission::STANDARD),
            vec!["log", "url", "window", "ui", "keyboard", "mouse", "clipboard", "screen"]
        );
        assert!(!LuaPermission::STANDARD.has(LuaPermission::SHELL));
        assert!(!LuaPermission::STANDARD.has(LuaPermission::FS));
        assert!(!LuaPermission::STANDARD.has(LuaPermission::HTTP));

        let parsed = parse_lua_permissions(&["safe", "keyboard", "http"]);
        assert!(parsed.has(LuaPermission::LOG));
        assert!(parsed.has(LuaPermission::URL));
        assert!(parsed.has(LuaPermission::KEYBOARD));
        assert!(parsed.has(LuaPermission::HTTP));
        assert!(!parsed.has(LuaPermission::FS));
    }

    #[test]
    fn authorization_store_remembers_session_grants_and_degrades_non_interactive() {
        let store = AuthorizationStore::new();
        let ctx = ScriptContext {
            script_id: "gesture:quick_paste".to_string(),
            script_name: "Quick Paste".to_string(),
            requested_perms: LuaPermission::CLIPBOARD | LuaPermission::KEYBOARD,
            interactive: true,
        };

        // 用户拒绝
        assert_eq!(
            store.decide(&ctx, |_| false),
            AuthorizationDecision::DeniedByUser
        );
        assert!(!store.is_authorized(&ctx.script_id, ctx.requested_perms));

        // 用户同意 -> 写入会话记忆，二次调用不再弹窗
        let mut prompt_calls = 0usize;
        assert_eq!(
            store.decide(&ctx, |_| {
                prompt_calls += 1;
                true
            }),
            AuthorizationDecision::Granted(ctx.requested_perms)
        );
        assert_eq!(
            store.decide(&ctx, |_| {
                prompt_calls += 1;
                false
            }),
            AuthorizationDecision::Granted(ctx.requested_perms)
        );
        assert_eq!(prompt_calls, 1);

        // 非交互且未授权的新脚本自动收敛到 Safe
        let bg_ctx = ScriptContext {
            script_id: "bg:unapproved".to_string(),
            script_name: "BG".to_string(),
            requested_perms: LuaPermission::SHELL,
            interactive: false,
        };
        assert_eq!(
            store.decide(&bg_ctx, |_| panic!("non-interactive must not prompt")),
            AuthorizationDecision::Granted(LuaPermission::SAFE)
        );
    }
}
