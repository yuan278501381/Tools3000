#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// Ed25519Verifier.h — RFC 8032 纯原生 Ed25519 发布清单签名校验器 (Tools3000Core)
//
// 职责：
//   1. 为应用内自动更新提供与 OS Authenticode 正交的独立密码学来源验真；
//   2. 零第三方库依赖、跨 x64/ARM64 一致、SHA-512 委托 Windows CNG 硬件实现；
//   3. 支持多官方发布公钥轮换表（SSOT），零停机平滑轮换密钥。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UPDATE_ED25519VERIFIER_H
#define TOOLS3000_CORE_UPDATE_ED25519VERIFIER_H

#include "core/utils/Export.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::core {

struct OfficialReleaseEd25519Key {
    const char* keyId;
    const char* publicKeyHex;  // 64 位小写十六进制 (32 字节原始 Ed25519 公钥)
};

/// 官方发布 Ed25519 公钥轮换表（SSOT：私钥仅托管于 GitHub Actions Secrets）
inline constexpr std::array<OfficialReleaseEd25519Key, 1> kOfficialReleaseEd25519Keys = {{
    {"t3k-rel-2026", "eb815815929a5adef6619b402dd4713d25c0e3481afd61f3bd42c417bf4cd3a2"},
}};

/// `SHA256SUMS.txt.sig` 解析结果（格式: `tools3000-ed25519-v1 <keyId> <base64-64-bytes>`）
struct ReleaseManifestSignature {
    std::string scheme;
    std::string keyId;
    std::array<uint8_t, 64> signatureBytes{};
};

/// 验证原始 RFC 8032 Ed25519 签名（严格执行规范 S < L 边界防延展性攻击）
TOOLS3000CORE_API bool verifyEd25519Signature(
    const uint8_t* message,
    size_t messageLen,
    const uint8_t signature[64],
    const uint8_t publicKey[32]) noexcept;

/// 解析 64 位十六进制公钥为 32 字节
TOOLS3000CORE_API bool decodeHex32(std::string_view hex, std::array<uint8_t, 32>& outBytes) noexcept;

/// 解析 `SHA256SUMS.txt.sig` 文本载荷
TOOLS3000CORE_API bool parseReleaseManifestSignature(
    std::string_view sigFileText,
    ReleaseManifestSignature& outSig,
    std::string& outFailReason);

/// 使用内置官方发布公钥表校验 `SHA256SUMS.txt` 原始字节流与其 `.sig` 文件
TOOLS3000CORE_API bool verifyOfficialReleaseManifest(
    std::string_view manifestBytes,
    std::string_view sigFileText,
    std::string& outMatchedKeyId,
    std::string& outFailReason);

/// 使用显式指定的 (keyId, publicKeyHex) 校验清单签名（用于测试及轮换验证）
TOOLS3000CORE_API bool verifyReleaseManifestWithKey(
    std::string_view manifestBytes,
    std::string_view sigFileText,
    std::string_view expectedKeyId,
    std::string_view publicKeyHex,
    std::string& outFailReason);

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UPDATE_ED25519VERIFIER_H
