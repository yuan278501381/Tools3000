// ─────────────────────────────────────────────────────────────────────────────
// TranslateCrypto.cpp — Win32 CNG (BCrypt) 翻译签名密码学原语实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/translate/TranslateCrypto.h"

#include <windows.h>
#include <bcrypt.h>

#include <cstdio>
#include <ctime>
#include <vector>

namespace tools3000::core::translate {

namespace {

constexpr const char* kHexLowerTable = "0123456789abcdef";

bool computeHash(
    LPCWSTR algId,
    const uint8_t* data,
    size_t dataLen,
    uint8_t* outDigest,
    size_t expectedDigestLen) {
    if (!outDigest || expectedDigestLen == 0u) return false;

    BCRYPT_ALG_HANDLE hAlg = nullptr;
    if (!BCRYPT_SUCCESS(BCryptOpenAlgorithmProvider(&hAlg, algId, nullptr, 0))) {
        return false;
    }

    bool ok = false;
    DWORD hashObjLen = 0;
    DWORD cbData = 0;
    DWORD digestLen = 0;
    if (BCRYPT_SUCCESS(BCryptGetProperty(
            hAlg, BCRYPT_OBJECT_LENGTH,
            reinterpret_cast<PUCHAR>(&hashObjLen), sizeof(hashObjLen), &cbData, 0)) &&
        BCRYPT_SUCCESS(BCryptGetProperty(
            hAlg, BCRYPT_HASH_LENGTH,
            reinterpret_cast<PUCHAR>(&digestLen), sizeof(digestLen), &cbData, 0)) &&
        digestLen == expectedDigestLen) {
        std::vector<uint8_t> hashObj(hashObjLen);
        BCRYPT_HASH_HANDLE hHash = nullptr;
        if (BCRYPT_SUCCESS(BCryptCreateHash(
                hAlg, &hHash, hashObj.data(), hashObjLen, nullptr, 0, 0))) {
            const PUCHAR dataPtr = (dataLen > 0u && data)
                ? const_cast<PUCHAR>(data)
                : nullptr;
            if (BCRYPT_SUCCESS(BCryptHashData(hHash, dataPtr, static_cast<ULONG>(dataLen), 0)) &&
                BCRYPT_SUCCESS(BCryptFinishHash(hHash, outDigest, static_cast<ULONG>(expectedDigestLen), 0))) {
                ok = true;
            }
            BCryptDestroyHash(hHash);
        }
    }

    BCryptCloseAlgorithmProvider(hAlg, 0);
    return ok;
}

bool unixToUtcTm(int64_t unixSeconds, std::tm& outTm) noexcept {
    const std::time_t tt = static_cast<std::time_t>(unixSeconds);
    return gmtime_s(&outTm, &tt) == 0;
}

} // namespace

std::string TranslateCrypto::toHexLower(const uint8_t* data, size_t len) {
    if (!data || len == 0u) return {};
    std::string out;
    out.resize(len * 2u);
    for (size_t i = 0; i < len; ++i) {
        out[i * 2u] = kHexLowerTable[(data[i] >> 4u) & 0x0Fu];
        out[i * 2u + 1u] = kHexLowerTable[data[i] & 0x0Fu];
    }
    return out;
}

bool TranslateCrypto::md5HexLower(std::string_view data, std::string& outHex) {
    outHex.clear();
    std::array<uint8_t, kMd5DigestBytes> digest{};
    if (!computeHash(
            BCRYPT_MD5_ALGORITHM,
            reinterpret_cast<const uint8_t*>(data.data()),
            data.size(),
            digest.data(),
            digest.size())) {
        return false;
    }
    outHex = toHexLower(digest.data(), digest.size());
    return true;
}

bool TranslateCrypto::sha256Bytes(
    std::string_view data,
    std::array<uint8_t, kSha256DigestBytes>& outDigest) {
    outDigest.fill(0);
    return computeHash(
        BCRYPT_SHA256_ALGORITHM,
        reinterpret_cast<const uint8_t*>(data.data()),
        data.size(),
        outDigest.data(),
        outDigest.size());
}

bool TranslateCrypto::sha256HexLower(std::string_view data, std::string& outHex) {
    outHex.clear();
    std::array<uint8_t, kSha256DigestBytes> digest{};
    if (!sha256Bytes(data, digest)) {
        return false;
    }
    outHex = toHexLower(digest.data(), digest.size());
    return true;
}

bool TranslateCrypto::hmacSha256Bytes(
    const uint8_t* key,
    size_t keyLen,
    std::string_view data,
    std::array<uint8_t, kSha256DigestBytes>& outDigest) {
    outDigest.fill(0);
    BCRYPT_ALG_HANDLE hAlg = nullptr;
    if (!BCRYPT_SUCCESS(BCryptOpenAlgorithmProvider(
            &hAlg, BCRYPT_SHA256_ALGORITHM, nullptr, BCRYPT_ALG_HANDLE_HMAC_FLAG))) {
        return false;
    }

    bool ok = false;
    DWORD hashObjLen = 0;
    DWORD cbData = 0;
    DWORD digestLen = 0;
    if (BCRYPT_SUCCESS(BCryptGetProperty(
            hAlg, BCRYPT_OBJECT_LENGTH,
            reinterpret_cast<PUCHAR>(&hashObjLen), sizeof(hashObjLen), &cbData, 0)) &&
        BCRYPT_SUCCESS(BCryptGetProperty(
            hAlg, BCRYPT_HASH_LENGTH,
            reinterpret_cast<PUCHAR>(&digestLen), sizeof(digestLen), &cbData, 0)) &&
        digestLen == kSha256DigestBytes) {
        std::vector<uint8_t> hashObj(hashObjLen);
        BCRYPT_HASH_HANDLE hHash = nullptr;
        // RFC 2104 允许空密钥；BCrypt 传入非空指针与 0 长度可兼容全版本 Windows
        static uint8_t kEmptyKeyByte = 0;
        PUCHAR keyPtr = (keyLen > 0u && key) ? const_cast<PUCHAR>(key) : &kEmptyKeyByte;
        if (BCRYPT_SUCCESS(BCryptCreateHash(
                hAlg, &hHash, hashObj.data(), hashObjLen, keyPtr, static_cast<ULONG>(keyLen), 0))) {
            const PUCHAR dataPtr = (!data.empty())
                ? const_cast<PUCHAR>(reinterpret_cast<const uint8_t*>(data.data()))
                : nullptr;
            if (BCRYPT_SUCCESS(BCryptHashData(hHash, dataPtr, static_cast<ULONG>(data.size()), 0)) &&
                BCRYPT_SUCCESS(BCryptFinishHash(hHash, outDigest.data(), static_cast<ULONG>(kSha256DigestBytes), 0))) {
                ok = true;
            }
            BCryptDestroyHash(hHash);
        }
    }

    BCryptCloseAlgorithmProvider(hAlg, 0);
    return ok;
}

bool TranslateCrypto::hmacSha256Bytes(
    std::string_view key,
    std::string_view data,
    std::array<uint8_t, kSha256DigestBytes>& outDigest) {
    return hmacSha256Bytes(
        reinterpret_cast<const uint8_t*>(key.data()),
        key.size(),
        data,
        outDigest);
}

bool TranslateCrypto::hmacSha256HexLower(
    const uint8_t* key,
    size_t keyLen,
    std::string_view data,
    std::string& outHex) {
    outHex.clear();
    std::array<uint8_t, kSha256DigestBytes> digest{};
    if (!hmacSha256Bytes(key, keyLen, data, digest)) {
        return false;
    }
    outHex = toHexLower(digest.data(), digest.size());
    return true;
}

bool TranslateCrypto::hmacSha256HexLower(
    std::string_view key,
    std::string_view data,
    std::string& outHex) {
    return hmacSha256HexLower(
        reinterpret_cast<const uint8_t*>(key.data()),
        key.size(),
        data,
        outHex);
}

std::string TranslateCrypto::generateRandomSalt() {
    uint64_t val = 0;
    if (!BCRYPT_SUCCESS(BCryptGenRandom(
            nullptr,
            reinterpret_cast<PUCHAR>(&val),
            sizeof(val),
            BCRYPT_USE_SYSTEM_PREFERRED_RNG))) {
        val = static_cast<uint64_t>(GetTickCount64()) ^ (static_cast<uint64_t>(GetCurrentProcessId()) << 24u);
    }
    return std::to_string(val);
}

std::string TranslateCrypto::formatUtcDateIso(int64_t unixSeconds) {
    std::tm utcTm{};
    if (!unixToUtcTm(unixSeconds, utcTm)) return "1970-01-01";
    char buf[16]{};
    std::snprintf(buf, sizeof(buf), "%04d-%02d-%02d",
                  utcTm.tm_year + 1900, utcTm.tm_mon + 1, utcTm.tm_mday);
    return std::string(buf);
}

std::string TranslateCrypto::formatUtcBasicDate(int64_t unixSeconds) {
    std::tm utcTm{};
    if (!unixToUtcTm(unixSeconds, utcTm)) return "19700101";
    char buf[16]{};
    std::snprintf(buf, sizeof(buf), "%04d%02d%02d",
                  utcTm.tm_year + 1900, utcTm.tm_mon + 1, utcTm.tm_mday);
    return std::string(buf);
}

std::string TranslateCrypto::formatUtcBasicDateTime(int64_t unixSeconds) {
    std::tm utcTm{};
    if (!unixToUtcTm(unixSeconds, utcTm)) return "19700101T000000Z";
    char buf[24]{};
    std::snprintf(buf, sizeof(buf), "%04d%02d%02dT%02d%02d%02dZ",
                  utcTm.tm_year + 1900, utcTm.tm_mon + 1, utcTm.tm_mday,
                  utcTm.tm_hour, utcTm.tm_min, utcTm.tm_sec);
    return std::string(buf);
}

} // namespace tools3000::core::translate
