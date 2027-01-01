//! 更新包单调信任棘轮与确定性失败熔断策略（纯函数 SSOT，含 `#420` 永久防回退不变量）。

use serde::{Deserialize, Serialize};

/// 当前宿主进程 Authenticode 签名信任等级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostAuthenticodeTier {
    #[default]
    Unsigned = 0,
    SelfSigned = 1,
    PublicCaTrusted = 2,
}

/// 目标更新资产的 Authenticode 签名状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetAuthenticodeState {
    #[default]
    NotApplicable = 0,
    Unsigned = 1,
    SelfSignedMatchedHost = 2,
    SelfSignedMismatch = 3,
    PublicCaTrusted = 4,
    TamperedOrInvalid = 5,
}

/// 发布清单或 `.sig` 签名文件的 HTTP 拉取状态分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestFetchStatus {
    Ok = 0,
    /// HTTP 404 / 410：远端明确不存在该文件（如老版本无 `.sig`）。
    NotFound = 1,
    /// 超时 / 断连 / 5xx / 限流：瞬态异常，绝不可误判为远端无签名。
    TransientError = 2,
}

/// 将网络与 HTTP 状态码分类为 `Ok` / `NotFound` / `TransientError`。
pub const fn classify_manifest_http_fetch(
    network_ok: bool,
    http_status: u32,
) -> ManifestFetchStatus {
    if network_ok && http_status == 200 {
        return ManifestFetchStatus::Ok;
    }
    if http_status == 404 || http_status == 410 {
        return ManifestFetchStatus::NotFound;
    }
    ManifestFetchStatus::TransientError
}

/// 权威发布清单（`SHA256SUMS.txt` + 可选 `SHA256SUMS.txt.sig`）聚合状态。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthoritativeManifestState {
    pub sums_body: String,
    pub expected_sha256: String,
    pub sig_body: String,
    pub ed25519_sig_present: bool,
    pub ed25519_sig_valid: bool,
    /// 所有已探测源均明确返回 404/410。
    pub ed25519_sig_not_found: bool,
    /// 至少一个源在拉取 `.sig` 时遇到网络瞬态超时/5xx。
    pub ed25519_sig_fetch_transient_failure: bool,
    pub ed25519_key_id: String,
    pub ed25519_fail_reason: String,
}

/// `#420` 补拉不变量：
/// - 尚未拿到目标资产预期 SHA-256 时必须拉取；
/// - 虽已拿到 SHA-256，但尚未拿到 `.sig` 且尚未确认远端明确 404 时，
///   下载完成后必须允许二次补拉 `.sig` 而绝不过早跳过。
pub fn needs_manifest_or_signature_fetch(state: &AuthoritativeManifestState) -> bool {
    if state.expected_sha256.is_empty() {
        return true;
    }
    !state.ed25519_sig_present && !state.ed25519_sig_not_found
}

/// 单调信任棘轮裁决输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTrustPolicyInput {
    pub is_exe: bool,
    pub require_signature: bool,
    pub sha256_checked: bool,
    pub sha256_matched: bool,
    pub ed25519_sig_present: bool,
    pub ed25519_sig_valid: bool,
    /// 仅 `.sig` 拉取遇到网络超时/5xx（非 404）时为 true。
    pub ed25519_sig_fetch_transient_failure: bool,
    pub ed25519_fail_reason: String,
    pub host_tier: HostAuthenticodeTier,
    pub target_auth_state: TargetAuthenticodeState,
    pub target_auth_reason: String,
}

impl Default for UpdateTrustPolicyInput {
    fn default() -> Self {
        Self {
            is_exe: false,
            require_signature: true,
            sha256_checked: false,
            sha256_matched: false,
            ed25519_sig_present: false,
            ed25519_sig_valid: false,
            ed25519_sig_fetch_transient_failure: false,
            ed25519_fail_reason: String::new(),
            host_tier: HostAuthenticodeTier::Unsigned,
            target_auth_state: TargetAuthenticodeState::NotApplicable,
            target_auth_reason: String::new(),
        }
    }
}

/// 单调信任棘轮裁决输出。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTrustDecision {
    pub allowed: bool,
    /// true 表示确定性策略/签名拒绝，同一 SHA-256 立即熔断禁止重下。
    pub terminal_failure: bool,
    /// true 表示 SHA-256 已匹配且无篡改，仅因 `.sig` 瞬态超时待补验，保留 `.part` 免重下。
    pub preserve_downloaded_asset: bool,
    pub error_code: String,
    pub detail: String,
    pub trust_mode: String,
}

/// 判断是否为确定性签名/策略拒绝（同一 version + sha256 换源重下必重复失败）。
pub fn is_terminal_update_failure(error_code: &str, detail: &str) -> bool {
    if error_code != "signatureInvalid" {
        return false;
    }
    if detail.is_empty() {
        return true;
    }
    matches!(
        detail,
        "target_no_signature"
            | "host_no_signature"
            | "signer_mismatch"
            | "host_trusted_downgrade_blocked"
            | "target_expired"
            | "target_revoked"
            | "target_explicit_distrust"
            | "target_bad_digest"
            | "ed25519_invalid"
            | "ed25519_key_unknown"
            | "ed25519_scheme_unsupported"
            | "ed25519_sig_malformed"
            | "ed25519_sig_decode_failed"
            | "ed25519_sig_empty"
            | "ed25519_manifest_empty"
    ) || detail.starts_with("target_")
        || detail.starts_with("host_")
        || detail.starts_with("ed25519_")
}

/// 纯函数单一事实源：根据 SHA-256、Ed25519 发布签名与 Authenticode 单调棘轮裁决更新包放行。
pub fn evaluate_update_trust_policy(input: &UpdateTrustPolicyInput) -> UpdateTrustDecision {
    let mut out = UpdateTrustDecision::default();

    // 1. 提供了预期 SHA-256 但不匹配 -> 传输损坏或镜像滞后（非终态，允许切源重试）
    if input.sha256_checked && !input.sha256_matched {
        out.error_code = "checksumMismatch".to_string();
        out.detail = "sha256_mismatch".to_string();
        return out;
    }

    // 2. 任何 .exe 携带损坏/吊销/过期/拉黑的 Authenticode 签名块 -> 零容忍立即熔断
    if input.is_exe && input.target_auth_state == TargetAuthenticodeState::TamperedOrInvalid {
        out.terminal_failure = true;
        out.error_code = "signatureInvalid".to_string();
        out.detail = if input.target_auth_reason.is_empty() {
            "target_signature_invalid".to_string()
        } else {
            input.target_auth_reason.clone()
        };
        return out;
    }

    // 3. 单调信任防降级棘轮：PublicCA 签名宿主绝不允许降级安装任何无公信 CA 签名的 .exe
    if input.is_exe
        && input.require_signature
        && input.host_tier == HostAuthenticodeTier::PublicCaTrusted
        && input.target_auth_state != TargetAuthenticodeState::PublicCaTrusted
    {
        out.terminal_failure = true;
        out.error_code = "signatureInvalid".to_string();
        out.detail = "host_trusted_downgrade_blocked".to_string();
        return out;
    }

    // 4. 远端提供了 .sig 时，Ed25519 验签必须有效（确定性签名失败立即熔断）
    if input.ed25519_sig_present && !input.ed25519_sig_valid {
        out.terminal_failure = true;
        out.error_code = "signatureInvalid".to_string();
        out.detail = if input.ed25519_fail_reason.is_empty() {
            "ed25519_invalid".to_string()
        } else {
            input.ed25519_fail_reason.clone()
        };
        return out;
    }

    // 5. Ed25519 官方签名有效 + 绑定资产 SHA-256 通过（且已通过第 2、3 步硬门禁）-> 安全放行
    if input.ed25519_sig_present
        && input.ed25519_sig_valid
        && input.sha256_checked
        && input.sha256_matched
    {
        out.allowed = true;
        out.trust_mode = if input.is_exe
            && input.target_auth_state == TargetAuthenticodeState::PublicCaTrusted
        {
            "public_ca_and_ed25519".to_string()
        } else {
            "ed25519_verified".to_string()
        };
        return out;
    }

    // 6. 仅当显式关闭强制验签（如本地开发构建 `require_signature == false`）时才允许回退放行；
    //    `require_signature == true` 时绝不允许 `.zip` 或 `.exe` 静默降级为未验签的 `sha256_only`。
    if !input.require_signature {
        out.allowed = true;
        out.trust_mode = if input.sha256_checked {
            "sha256_only".to_string()
        } else {
            "dev_unverified".to_string()
        };
        return out;
    }

    // 7. 需签名的 `.exe` 且无 Ed25519 放行路径 -> 仅允许已验证发布者身份的 Authenticode（公网 CA 或同源签名）；
    //    `.zip` 无 Authenticode 载体，在 `require_signature == true` 下强制要求有效 Ed25519 `.sig`。
    if input.is_exe && input.target_auth_state == TargetAuthenticodeState::PublicCaTrusted {
        out.allowed = true;
        out.trust_mode = "public_ca_only".to_string();
        return out;
    }
    if input.is_exe && input.target_auth_state == TargetAuthenticodeState::SelfSignedMatchedHost {
        out.allowed = true;
        out.trust_mode = "matched_host_signer".to_string();
        return out;
    }

    // 7.5 #420 不变量：`.sig` 瞬态网络超时/5xx 绝不误判为终态 `target_no_signature` 熔断；
    // 严格不放行安装，且当 SHA-256 已匹配时保留 `.part` 文件免重下。
    if !input.ed25519_sig_present && input.ed25519_sig_fetch_transient_failure {
        out.allowed = false;
        out.terminal_failure = false;
        out.preserve_downloaded_asset = input.sha256_checked && input.sha256_matched;
        out.error_code = "signatureFetchFailed".to_string();
        out.detail = "ed25519_sig_fetch_transient".to_string();
        return out;
    }

    out.allowed = false;
    out.terminal_failure = true;
    out.error_code = "signatureInvalid".to_string();
    out.detail = if !input.target_auth_reason.is_empty() {
        input.target_auth_reason.clone()
    } else if !input.is_exe || input.target_auth_state == TargetAuthenticodeState::Unsigned {
        "target_no_signature".to_string()
    } else {
        "signer_mismatch".to_string()
    };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_without_ed25519_sig_never_downgrades_to_sha256_only_when_signature_required() {
        // 1. `.zip` 在 `.sig` 404（!ed25519_sig_present）且 `require_signature == true` 时必须终态拒绝
        let zip_404 = UpdateTrustPolicyInput {
            is_exe: false,
            require_signature: true,
            sha256_checked: true,
            sha256_matched: true,
            ed25519_sig_present: false,
            ed25519_sig_valid: false,
            ed25519_sig_fetch_transient_failure: false,
            ..Default::default()
        };
        let dec = evaluate_update_trust_policy(&zip_404);
        assert!(!dec.allowed);
        assert!(dec.terminal_failure);
        assert_eq!(dec.error_code, "signatureInvalid");
        assert_eq!(dec.detail, "target_no_signature");
        assert_ne!(dec.trust_mode, "sha256_only");

        // 2. `.zip` 在 `.sig` 瞬态拉取失败时走 #420 保留 `.part`，但绝不放行 `sha256_only`
        let zip_transient = UpdateTrustPolicyInput {
            ed25519_sig_fetch_transient_failure: true,
            ..zip_404.clone()
        };
        let dec_t = evaluate_update_trust_policy(&zip_transient);
        assert!(!dec_t.allowed);
        assert!(!dec_t.terminal_failure);
        assert!(dec_t.preserve_downloaded_asset);
        assert_eq!(dec_t.error_code, "signatureFetchFailed");

        // 3. `.zip` 即使 `target_auth_state` 被误传为 PublicCaTrusted 也绝不允许绕过 Ed25519
        let zip_auth_spoof = UpdateTrustPolicyInput {
            target_auth_state: TargetAuthenticodeState::PublicCaTrusted,
            ..zip_404
        };
        let dec_spoof = evaluate_update_trust_policy(&zip_auth_spoof);
        assert!(!dec_spoof.allowed);
        assert!(dec_spoof.terminal_failure);

        // 4. `.zip` 具备有效 Ed25519 + SHA-256 匹配时正常放行
        let zip_valid = UpdateTrustPolicyInput {
            is_exe: false,
            require_signature: true,
            sha256_checked: true,
            sha256_matched: true,
            ed25519_sig_present: true,
            ed25519_sig_valid: true,
            ..Default::default()
        };
        let dec_ok = evaluate_update_trust_policy(&zip_valid);
        assert!(dec_ok.allowed);
        assert_eq!(dec_ok.trust_mode, "ed25519_verified");
    }

    #[test]
    fn exe_without_sig_requires_verified_authenticode_and_never_uses_sha256_only() {
        // 无 `.sig` 且无有效 Authenticode 的 `.exe` 必须终态拒绝
        let unsigned_exe = UpdateTrustPolicyInput {
            is_exe: true,
            require_signature: true,
            sha256_checked: true,
            sha256_matched: true,
            ed25519_sig_present: false,
            ed25519_sig_valid: false,
            host_tier: HostAuthenticodeTier::Unsigned,
            target_auth_state: TargetAuthenticodeState::Unsigned,
            ..Default::default()
        };
        let dec_u = evaluate_update_trust_policy(&unsigned_exe);
        assert!(!dec_u.allowed);
        assert!(dec_u.terminal_failure);
        assert_eq!(dec_u.detail, "target_no_signature");

        // 无 `.sig` 但携带已验证发布者的公信 CA Authenticode 时可回退 `public_ca_only`
        let ca_exe = UpdateTrustPolicyInput {
            host_tier: HostAuthenticodeTier::PublicCaTrusted,
            target_auth_state: TargetAuthenticodeState::PublicCaTrusted,
            ..unsigned_exe
        };
        let dec_ca = evaluate_update_trust_policy(&ca_exe);
        assert!(dec_ca.allowed);
        assert_eq!(dec_ca.trust_mode, "public_ca_only");

        // 仅在开发模式显式关闭 `require_signature` 时才允许 `sha256_only`
        let dev_zip = UpdateTrustPolicyInput {
            is_exe: false,
            require_signature: false,
            sha256_checked: true,
            sha256_matched: true,
            ..Default::default()
        };
        let dec_dev = evaluate_update_trust_policy(&dev_zip);
        assert!(dec_dev.allowed);
        assert_eq!(dec_dev.trust_mode, "sha256_only");
    }
}
