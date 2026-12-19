#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TranslateCrypto.h — 翻译引擎签名密码学原语 (Win32 CNG / BCrypt 零第三方依赖)
//
// 职责:
//   为百度翻译 (MD5)、腾讯云 TMT (TC3-HMAC-SHA256)、火山翻译 (HMAC-SHA256)
//   提供标准、确定性、原生兼容 x64/ARM64 的摘要与签名计算原语。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_TRANSLATECRYPTO_H
#define TOOLS3000_CORE_TRANSLATE_TRANSLATECRYPTO_H

#include "core/utils/Export.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::core::translate {

class TOOLS3000CORE_API TranslateCrypto final {
public:
    static constexpr size_t kMd5DigestBytes = 16u;
    static constexpr size_t kSha256DigestBytes = 32u;

    /// 将字节数组编码为小写十六进制字符串
    static std::string toHexLower(const uint8_t* data, size_t len);

    /// 计算 MD5 摘要并返回 32 位小写十六进制字符串（百度翻译签名专用）
    static bool md5HexLower(std::string_view data, std::string& outHex);

    /// 计算 SHA-256 原始 32 字节摘要
    static bool sha256Bytes(std::string_view data, std::array<uint8_t, kSha256DigestBytes>& outDigest);

    /// 计算 SHA-256 摘要并返回 64 位小写十六进制字符串
    static bool sha256HexLower(std::string_view data, std::string& outHex);

    /// 计算 HMAC-SHA256 原始 32 字节摘要
    static bool hmacSha256Bytes(
        const uint8_t* key,
        size_t keyLen,
        std::string_view data,
        std::array<uint8_t, kSha256DigestBytes>& outDigest);

    /// 计算 HMAC-SHA256 原始 32 字节摘要（字符串密钥便捷重载）
    static bool hmacSha256Bytes(
        std::string_view key,
        std::string_view data,
        std::array<uint8_t, kSha256DigestBytes>& outDigest);

    /// 计算 HMAC-SHA256 并返回 64 位小写十六进制字符串
    static bool hmacSha256HexLower(
        const uint8_t* key,
        size_t keyLen,
        std::string_view data,
        std::string& outHex);

    /// 计算 HMAC-SHA256 并返回 64 位小写十六进制字符串（字符串密钥便捷重载）
    static bool hmacSha256HexLower(
        std::string_view key,
        std::string_view data,
        std::string& outHex);

    /// 使用 BCryptGenRandom 生成非可预测十进制随机盐值字符串
    static std::string generateRandomSalt();

    /// 将 Unix 秒时间戳格式化为 UTC "YYYY-MM-DD"（腾讯 TC3 日期作用域）
    static std::string formatUtcDateIso(int64_t unixSeconds);

    /// 将 Unix 秒时间戳格式化为 UTC "YYYYMMDD"（火山 v4 日期作用域）
    static std::string formatUtcBasicDate(int64_t unixSeconds);

    /// 将 Unix 秒时间戳格式化为 UTC "YYYYMMDDTHHMMSSZ"（火山 v4 X-Date 请求头）
    static std::string formatUtcBasicDateTime(int64_t unixSeconds);
};

} // namespace tools3000::core::translate

#endif // TOOLS3000_CORE_TRANSLATE_TRANSLATECRYPTO_H
