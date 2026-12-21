#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// UpdateTrustPolicy.h — 更新包单调信任棘轮与确定性失败熔断策略 (纯函数 SSOT)
//
// 职责：
//   1. 将「更新包来源真实性 (Ed25519 + SHA-256)」与「Windows OS Authenticode 签名」正交解耦；
//   2. 实现单调信任棘轮：
//      - 未来公网受信任 CA 签名宿主（如 SignPath）绝不允许降级安装任何无公信 CA 签名的 .exe；
//      - 无公信 CA 签名阶段（GitHub Actions 透明构建 / 过渡自签）通过内置官方 Ed25519 公钥
//        验证 SHA256SUMS.txt.sig + 文件 SHA-256，即安全放行（Setup.exe 与 Portable.zip 统一闭环）；
//      - 无 .sig 的历史版本自动回退原有公信 CA 或同源签名校验。
//   3. 精确区分「瞬态传输错误（允许切源/重试）」与「确定性信任策略失败（同 SHA-256 立即熔断）」。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UPDATE_UPDATETRUSTPOLICY_H
#define TOOLS3000_CORE_UPDATE_UPDATETRUSTPOLICY_H

#include <string>
#include <string_view>

namespace tools3000::core {

enum class HostAuthenticodeTier {
    Unsigned = 0,         // 无 Authenticode 签名（如纯 GitHub Actions SLSA 构建）
    SelfSigned = 1,       // 自签名过渡证书（根不在系统受信任 CA 中，但 PKCS#7 与 PE 摘要完整）
    PublicCaTrusted = 2,  // 系统受信任公网 CA 签名（如未来 SignPath / Azure Trusted Signing）
};

enum class TargetAuthenticodeState {
    NotApplicable = 0,         // 非 .exe 资产（如 .zip 便携包）或未检
    Unsigned = 1,              // PE 无嵌入式 Authenticode 签名 (TRUST_E_NOSIGNATURE)
    SelfSignedMatchedHost = 2, // 自签名且与当前宿主签名指纹 100% 一致
    SelfSignedMismatch = 3,    // 自签名但与宿主不一致（或宿主无签名）
    PublicCaTrusted = 4,       // 通过系统受信任公网 CA 完整验签 (ERROR_SUCCESS)
    TamperedOrInvalid = 5,     // 签名摘要损坏 (BAD_DIGEST)、过期、吊销或显式拉黑
};

enum class ManifestFetchStatus : uint8_t {
    Ok = 0,
    NotFound = 1,       // HTTP 404 / 410：远端明确不存在该文件（如历史老版本无 .sig）
    TransientError = 2, // 超时 / 断连 / 5xx / 限流：瞬态网络异常，绝不可误判为远端无签名
};

inline constexpr ManifestFetchStatus classifyManifestHttpFetch(
    bool networkOk,
    uint32_t httpStatus) noexcept {
    if (networkOk && httpStatus == 200u) {
        return ManifestFetchStatus::Ok;
    }
    if (httpStatus == 404u || httpStatus == 410u) {
        return ManifestFetchStatus::NotFound;
    }
    return ManifestFetchStatus::TransientError;
}

/// 权威发布清单（SHA256SUMS.txt + 可选 SHA256SUMS.txt.sig）拉取与验签聚合状态 (SSOT)
struct AuthoritativeManifestState {
    std::string sumsBody;
    std::string expectedSha256;
    std::string sigBody;
    bool ed25519SigPresent = false;
    bool ed25519SigValid = false;
    bool ed25519SigNotFound = false;            // 所有已探测源均明确返回 404/410
    bool ed25519SigFetchTransientFailure = false; // 至少一个源在拉取 .sig 时遇到网络瞬态错误
    std::string ed25519KeyId;
    std::string ed25519FailReason;
};

/// 判断是否仍需拉取或补拉清单/签名：
/// - 尚未拿到目标资产 SHA-256 时需要拉取；
/// - 虽已拿到 SHA-256，但尚未拿到 .sig 且尚未确认远端明确 404 时，下载完成后必须允许二次补拉 .sig（#420）。
inline bool needsManifestOrSignatureFetch(const AuthoritativeManifestState& state) noexcept {
    if (state.expectedSha256.empty()) {
        return true;
    }
    return !state.ed25519SigPresent && !state.ed25519SigNotFound;
}

struct UpdateTrustPolicyInput {
    bool isExe = false;
    bool requireSignature = true;  // 生产构建或镜像下载为 true；开发本地调试构建直连官方源为 false
    bool sha256Checked = false;
    bool sha256Matched = false;
    bool ed25519SigPresent = false;
    bool ed25519SigValid = false;
    bool ed25519SigFetchTransientFailure = false; // 仅 .sig 拉取遇到网络超时/5xx（非 404）时为 true
    std::string ed25519FailReason;
    HostAuthenticodeTier hostTier = HostAuthenticodeTier::Unsigned;
    TargetAuthenticodeState targetAuthState = TargetAuthenticodeState::NotApplicable;
    std::string targetAuthReason;
};

struct UpdateTrustDecision {
    bool allowed = false;
    bool terminalFailure = false;         // true = 确定性策略/签名拒绝，同一 SHA-256 立即熔断禁止重下
    bool preserveDownloadedAsset = false; // true = SHA-256 完整且无篡改，仅因 .sig 瞬态超时待补验，保留 .part 免重下 50MB
    std::string errorCode;                // "" | "checksumMismatch" | "signatureInvalid" | "signatureFetchFailed"
    std::string detail;                   // 细粒度诊断码（如 target_no_signature / ed25519_sig_fetch_transient）
    std::string trustMode;                // 放行依据（public_ca_and_ed25519 / ed25519_verified / public_ca_only / matched_host_signer / sha256_only）
};

/// 判断是否为确定性验签/策略拒绝（同一 version + sha256 换源重下必重复失败）
inline bool isTerminalUpdateFailure(std::string_view errorCode, std::string_view detail) noexcept {
    if (errorCode != "signatureInvalid") {
        return false;
    }
    if (detail.empty()) {
        return true;
    }
    // 任何可由单文件本身决定结果的签名拒绝均立即熔断，不再耗费用户流量反复重下
    return detail == "target_no_signature" ||
           detail == "host_no_signature" ||
           detail == "signer_mismatch" ||
           detail == "host_trusted_downgrade_blocked" ||
           detail == "target_expired" ||
           detail == "target_revoked" ||
           detail == "target_explicit_distrust" ||
           detail == "target_bad_digest" ||
           detail == "ed25519_invalid" ||
           detail == "ed25519_key_unknown" ||
           detail == "ed25519_scheme_unsupported" ||
           detail == "ed25519_sig_malformed" ||
           detail == "ed25519_sig_decode_failed" ||
           detail == "ed25519_sig_empty" ||
           detail == "ed25519_manifest_empty" ||
           detail.rfind("target_", 0) == 0 ||
           detail.rfind("host_", 0) == 0 ||
           detail.rfind("ed25519_", 0) == 0;
}

/// 纯函数单一事实源：根据 SHA-256、Ed25519 发布签名与 Authenticode 棘轮裁决更新包放行与熔断策略
inline UpdateTrustDecision evaluateUpdateTrustPolicy(const UpdateTrustPolicyInput& in) {
    UpdateTrustDecision out{};

    // 1. 若提供了预期 SHA-256 但不匹配 -> 传输损坏或镜像过期（非终态，允许切源重试）
    if (in.sha256Checked && !in.sha256Matched) {
        out.allowed = false;
        out.terminalFailure = false;
        out.errorCode = "checksumMismatch";
        out.detail = "sha256_mismatch";
        return out;
    }

    // 2. 任何 .exe 携带了损坏/吊销/过期/拉黑的 Authenticode 签名块 -> 零容忍拦截
    if (in.isExe && in.targetAuthState == TargetAuthenticodeState::TamperedOrInvalid) {
        out.allowed = false;
        out.terminalFailure = true;
        out.errorCode = "signatureInvalid";
        out.detail = in.targetAuthReason.empty() ? "target_signature_invalid" : in.targetAuthReason;
        return out;
    }

    // 3. 单调防降级棘轮：已具备公网受信任 CA 签名的宿主（未来 SignPath）绝不允许降级安装无公信 CA 签名的 .exe
    if (in.isExe && in.requireSignature &&
        in.hostTier == HostAuthenticodeTier::PublicCaTrusted &&
        in.targetAuthState != TargetAuthenticodeState::PublicCaTrusted) {
        out.allowed = false;
        out.terminalFailure = true;
        out.errorCode = "signatureInvalid";
        out.detail = "host_trusted_downgrade_blocked";
        return out;
    }

    // 4. 若远端提供了 SHA256SUMS.txt.sig，则 Ed25519 验签必须有效（绝不容忍被篡改的 .sig）
    if (in.ed25519SigPresent && !in.ed25519SigValid) {
        out.allowed = false;
        out.terminalFailure = true;
        out.errorCode = "signatureInvalid";
        out.detail = in.ed25519FailReason.empty() ? "ed25519_invalid" : in.ed25519FailReason;
        return out;
    }

    // 5. Ed25519 官方发布签名通过 + 绑定资产 SHA-256 通过（且已过第 2、3 步硬门禁）-> 放行！
    if (in.ed25519SigPresent && in.ed25519SigValid && in.sha256Checked && in.sha256Matched) {
        out.allowed = true;
        out.trustMode = (in.isExe && in.targetAuthState == TargetAuthenticodeState::PublicCaTrusted)
            ? "public_ca_and_ed25519"
            : "ed25519_verified";
        return out;
    }

    // 6. 无 .sig 的历史版本或无需签名的场景回退处理
    if (!in.isExe || !in.requireSignature) {
        out.allowed = true;
        out.trustMode = in.sha256Checked ? "sha256_only" : "dev_unverified";
        return out;
    }

    // 7. 需要签名的 .exe 且未通过 Ed25519 路径 -> 回退传统 Authenticode（公网 CA 或同源签名）
    if (in.targetAuthState == TargetAuthenticodeState::PublicCaTrusted) {
        out.allowed = true;
        out.trustMode = "public_ca_only";
        return out;
    }
    if (in.targetAuthState == TargetAuthenticodeState::SelfSignedMatchedHost) {
        out.allowed = true;
        out.trustMode = "matched_host_signer";
        return out;
    }

    // 7.5 #420：若并非远端缺失 .sig，而是拉取 .sig 遇到瞬态网络超时/5xx，绝不误判为确定性 target_no_signature 熔断；
    //     严守零信任不放行安装，但当 SHA-256 已 100% 匹配时保留已下完的 .part 文件，下次重试 0 字节秒补 .sig 即可放行。
    if (!in.ed25519SigPresent && in.ed25519SigFetchTransientFailure) {
        out.allowed = false;
        out.terminalFailure = false;
        out.preserveDownloadedAsset = (in.sha256Checked && in.sha256Matched);
        out.errorCode = "signatureFetchFailed";
        out.detail = "ed25519_sig_fetch_transient";
        return out;
    }

    out.allowed = false;
    out.terminalFailure = true;
    out.errorCode = "signatureInvalid";
    if (!in.targetAuthReason.empty()) {
        out.detail = in.targetAuthReason;
    } else if (in.targetAuthState == TargetAuthenticodeState::Unsigned) {
        out.detail = "target_no_signature";
    } else {
        out.detail = "signer_mismatch";
    }
    return out;
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UPDATE_UPDATETRUSTPOLICY_H
