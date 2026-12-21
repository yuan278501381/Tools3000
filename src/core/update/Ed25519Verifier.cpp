// ─────────────────────────────────────────────────────────────────────────────
// Ed25519Verifier.cpp — RFC 8032 纯原生 Ed25519 验签实现 (TweetNaCl 曲线算术 + CNG SHA-512)
// ─────────────────────────────────────────────────────────────────────────────

#include "core/update/Ed25519Verifier.h"

#include <windows.h>
#include <bcrypt.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstring>
#include <vector>

namespace tools3000::core {
namespace {

using i64 = int64_t;
using u8 = uint8_t;
using gf = i64[16];

// Ed25519 群阶 L = 2^252 + 27742317777372353535851937790883648493 (little-endian)
constexpr u8 kOrderL[32] = {
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58,
    0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10
};

constexpr gf kGf0 = {0};
constexpr gf kGf1 = {1};
constexpr gf kD = {
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070,
    0xe898, 0x7779, 0x4079, 0x8cc7, 0xfe73, 0x2b6f, 0x6cee, 0x5203
};
constexpr gf kD2 = {
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0,
    0xd130, 0xeef3, 0x80f2, 0x198e, 0xfce7, 0x56df, 0xd9dc, 0x2406
};
constexpr gf kX = {
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c,
    0xdc5c, 0xfdd6, 0xe231, 0xc0a4, 0x53fe, 0xcd6e, 0x36d3, 0x2169
};
constexpr gf kY = {
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666
};
constexpr gf kI = {
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43,
    0xd7a7, 0x3dfb, 0x0099, 0x2b4d, 0xdf0b, 0x4fc1, 0x2480, 0x2b83
};

bool computeSha512ThreeParts(
    const u8* p1, size_t n1,
    const u8* p2, size_t n2,
    const u8* p3, size_t n3,
    u8 outHash[64]) noexcept {
    BCRYPT_ALG_HANDLE alg = nullptr;
    BCRYPT_HASH_HANDLE hash = nullptr;
    bool ok = false;
    do {
        if (BCryptOpenAlgorithmProvider(&alg, BCRYPT_SHA512_ALGORITHM, nullptr, 0) != 0) break;
        DWORD hashObjLen = 0;
        DWORD cbData = 0;
        if (BCryptGetProperty(alg, BCRYPT_OBJECT_LENGTH,
                              reinterpret_cast<PUCHAR>(&hashObjLen), sizeof(hashObjLen),
                              &cbData, 0) != 0 ||
            hashObjLen == 0) {
            break;
        }
        std::vector<u8> hashObj(hashObjLen);
        if (BCryptCreateHash(alg, &hash, hashObj.data(), hashObjLen, nullptr, 0, 0) != 0) break;

        auto feed = [&](const u8* ptr, size_t len) -> bool {
            size_t off = 0;
            while (off < len) {
                const ULONG chunk = static_cast<ULONG>((std::min)(len - off, static_cast<size_t>(0x40000000u)));
                if (BCryptHashData(hash, const_cast<PUCHAR>(ptr + off), chunk, 0) != 0) return false;
                off += chunk;
            }
            return true;
        };
        if (n1 > 0 && (!p1 || !feed(p1, n1))) break;
        if (n2 > 0 && (!p2 || !feed(p2, n2))) break;
        if (n3 > 0 && (!p3 || !feed(p3, n3))) break;
        if (BCryptFinishHash(hash, outHash, 64, 0) != 0) break;
        ok = true;
    } while (false);

    if (hash) BCryptDestroyHash(hash);
    if (alg) BCryptCloseAlgorithmProvider(alg, 0);
    return ok;
}

bool isCanonicalScalar(const u8 s[32]) noexcept {
    // 严格校验 0 <= s < L（RFC 8032 §5.1.7 防签名延展性）
    for (int i = 31; i >= 0; --i) {
        if (s[i] < kOrderL[i]) return true;
        if (s[i] > kOrderL[i]) return false;
    }
    return false;  // s == L 非法
}

void set25519(gf r, const gf a) noexcept {
    for (int i = 0; i < 16; ++i) r[i] = a[i];
}

void car25519(gf o) noexcept {
    for (int i = 0; i < 16; ++i) {
        o[i] += (1LL << 16);
        const i64 c = o[i] >> 16;
        o[(i + 1) * (i < 15)] += c - 1 + 37 * (c - 1) * (i == 15);
        o[i] -= c << 16;
    }
}

void sel25519(gf p, gf q, int b) noexcept {
    const i64 c = ~(static_cast<i64>(b) - 1);
    for (int i = 0; i < 16; ++i) {
        const i64 t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

void pack25519(u8 o[32], const gf n) noexcept {
    gf m{}, t{};
    for (int i = 0; i < 16; ++i) t[i] = n[i];
    car25519(t);
    car25519(t);
    car25519(t);
    for (int j = 0; j < 2; ++j) {
        m[0] = t[0] - 0xffed;
        for (int i = 1; i < 15; ++i) {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        const int b = static_cast<int>((m[15] >> 16) & 1);
        m[14] &= 0xffff;
        sel25519(t, m, 1 - b);
    }
    for (int i = 0; i < 16; ++i) {
        o[2 * i] = static_cast<u8>(t[i] & 0xff);
        o[2 * i + 1] = static_cast<u8>(t[i] >> 8);
    }
}

int neq25519(const gf a, const gf b) noexcept {
    u8 c[32]{}, d[32]{};
    pack25519(c, a);
    pack25519(d, b);
    uint32_t diff = 0;
    for (int i = 0; i < 32; ++i) diff |= static_cast<uint32_t>(c[i] ^ d[i]);
    return diff != 0 ? 1 : 0;
}

u8 par25519(const gf a) noexcept {
    u8 d[32]{};
    pack25519(d, a);
    return static_cast<u8>(d[0] & 1);
}

void unpack25519(gf o, const u8 n[32]) noexcept {
    for (int i = 0; i < 16; ++i) {
        o[i] = static_cast<i64>(n[2 * i]) + (static_cast<i64>(n[2 * i + 1]) << 8);
    }
    o[15] &= 0x7fff;
}

void gfAdd(gf o, const gf a, const gf b) noexcept {
    for (int i = 0; i < 16; ++i) o[i] = a[i] + b[i];
}

void gfSub(gf o, const gf a, const gf b) noexcept {
    for (int i = 0; i < 16; ++i) o[i] = a[i] - b[i];
}

void gfMul(gf o, const gf a, const gf b) noexcept {
    i64 t[31]{};
    for (int i = 0; i < 16; ++i) {
        for (int j = 0; j < 16; ++j) {
            t[i + j] += a[i] * b[j];
        }
    }
    for (int i = 0; i < 15; ++i) t[i] += 38 * t[i + 16];
    for (int i = 0; i < 16; ++i) o[i] = t[i];
    car25519(o);
    car25519(o);
}

void gfSqr(gf o, const gf a) noexcept {
    gfMul(o, a, a);
}

void inv25519(gf o, const gf i) noexcept {
    gf c{};
    for (int a = 0; a < 16; ++a) c[a] = i[a];
    for (int a = 253; a >= 0; --a) {
        gfSqr(c, c);
        if (a != 2 && a != 4) gfMul(c, c, i);
    }
    for (int a = 0; a < 16; ++a) o[a] = c[a];
}

void pow2523(gf o, const gf i) noexcept {
    gf c{};
    for (int a = 0; a < 16; ++a) c[a] = i[a];
    for (int a = 250; a >= 0; --a) {
        gfSqr(c, c);
        if (a != 1) gfMul(c, c, i);
    }
    for (int a = 0; a < 16; ++a) o[a] = c[a];
}

void ptAdd(gf p[4], gf q[4]) noexcept {
    gf a{}, b{}, c{}, d{}, t{}, e{}, f{}, g{}, h{};
    gfSub(a, p[1], p[0]);
    gfSub(t, q[1], q[0]);
    gfMul(a, a, t);
    gfAdd(b, p[0], p[1]);
    gfAdd(t, q[0], q[1]);
    gfMul(b, b, t);
    gfMul(c, p[3], q[3]);
    gfMul(c, c, kD2);
    gfMul(d, p[2], q[2]);
    gfAdd(d, d, d);
    gfSub(e, b, a);
    gfSub(f, d, c);
    gfAdd(g, d, c);
    gfAdd(h, b, a);

    gfMul(p[0], e, f);
    gfMul(p[1], h, g);
    gfMul(p[2], g, f);
    gfMul(p[3], e, h);
}

void cswap(gf p[4], gf q[4], u8 b) noexcept {
    for (int i = 0; i < 4; ++i) sel25519(p[i], q[i], b);
}

void packPoint(u8 r[32], gf p[4]) noexcept {
    gf tx{}, ty{}, zi{};
    inv25519(zi, p[2]);
    gfMul(tx, p[0], zi);
    gfMul(ty, p[1], zi);
    pack25519(r, ty);
    r[31] ^= static_cast<u8>(par25519(tx) << 7);
}

void scalarmult(gf p[4], gf q[4], const u8 s[32]) noexcept {
    set25519(p[0], kGf0);
    set25519(p[1], kGf1);
    set25519(p[2], kGf1);
    set25519(p[3], kGf0);
    for (int i = 255; i >= 0; --i) {
        const u8 b = static_cast<u8>((s[i / 8] >> (i & 7)) & 1);
        cswap(p, q, b);
        ptAdd(q, p);
        ptAdd(p, p);
        cswap(p, q, b);
    }
}

void scalarbase(gf p[4], const u8 s[32]) noexcept {
    gf q[4]{};
    set25519(q[0], kX);
    set25519(q[1], kY);
    set25519(q[2], kGf1);
    gfMul(q[3], kX, kY);
    scalarmult(p, q, s);
}

int unpackneg(gf r[4], const u8 p[32]) noexcept {
    gf t{}, chk{}, num{}, den{}, den2{}, den4{}, den6{};
    set25519(r[2], kGf1);
    unpack25519(r[1], p);
    gfSqr(num, r[1]);
    gfMul(den, num, kD);
    gfSub(num, num, r[2]);
    gfAdd(den, r[2], den);

    gfSqr(den2, den);
    gfSqr(den4, den2);
    gfMul(den6, den4, den2);
    gfMul(t, den6, num);
    gfMul(t, t, den);

    pow2523(t, t);
    gfMul(t, t, num);
    gfMul(t, t, den);
    gfMul(t, t, den);
    gfMul(r[0], t, den);

    gfSqr(chk, r[0]);
    gfMul(chk, chk, den);
    if (neq25519(chk, num)) gfMul(r[0], r[0], kI);

    gfSqr(chk, r[0]);
    gfMul(chk, chk, den);
    if (neq25519(chk, num)) return -1;

    if (par25519(r[0]) == (p[31] >> 7)) gfSub(r[0], kGf0, r[0]);

    gfMul(r[3], r[0], r[1]);
    return 0;
}

void modL(u8 r[32], i64 x[64]) noexcept {
    for (int i = 63; i >= 32; --i) {
        i64 carry = 0;
        for (int j = i - 32; j < i - 12; ++j) {
            x[j] += carry - 16 * x[i] * static_cast<i64>(kOrderL[j - (i - 32)]);
            carry = (x[j] + 128) >> 8;
            x[j] -= carry << 8;
        }
        x[i - 12] += carry;
        x[i] = 0;
    }
    i64 carry = 0;
    for (int j = 0; j < 32; ++j) {
        x[j] += carry - (x[31] >> 4) * static_cast<i64>(kOrderL[j]);
        carry = x[j] >> 8;
        x[j] &= 255;
    }
    for (int j = 0; j < 32; ++j) x[j] -= carry * static_cast<i64>(kOrderL[j]);
    for (int i = 0; i < 32; ++i) {
        x[i + 1] += x[i] >> 8;
        r[i] = static_cast<u8>(x[i] & 255);
    }
}

void reduce64(u8 r[64]) noexcept {
    i64 x[64]{};
    for (int i = 0; i < 64; ++i) x[i] = static_cast<i64>(r[i]);
    for (int i = 0; i < 64; ++i) r[i] = 0;
    modL(r, x);
}

bool constantTimeEqual32(const u8 a[32], const u8 b[32]) noexcept {
    uint32_t diff = 0;
    for (int i = 0; i < 32; ++i) diff |= static_cast<uint32_t>(a[i] ^ b[i]);
    return diff == 0;
}

int decodeHexNibble(char ch) noexcept {
    if (ch >= '0' && ch <= '9') return ch - '0';
    if (ch >= 'a' && ch <= 'f') return 10 + (ch - 'a');
    if (ch >= 'A' && ch <= 'F') return 10 + (ch - 'A');
    return -1;
}

int base64CharValue(unsigned char ch) noexcept {
    if (ch >= 'A' && ch <= 'Z') return ch - 'A';
    if (ch >= 'a' && ch <= 'z') return 26 + (ch - 'a');
    if (ch >= '0' && ch <= '9') return 52 + (ch - '0');
    if (ch == '+') return 62;
    if (ch == '/') return 63;
    return -1;
}

bool decodeBase64Exact64(std::string_view b64, std::array<uint8_t, 64>& outBytes) noexcept {
    // 64 bytes -> 88 base64 chars with "==" padding (or 86 unpadded)
    std::string clean;
    clean.reserve(b64.size());
    for (char ch : b64) {
        if (!std::isspace(static_cast<unsigned char>(ch))) clean.push_back(ch);
    }
    if (clean.size() != 88 && clean.size() != 86) return false;
    if (clean.size() == 86) clean += "==";
    if (clean[86] != '=' || clean[87] != '=') return false;

    size_t outIdx = 0;
    for (size_t i = 0; i < 88; i += 4) {
        const int v0 = base64CharValue(static_cast<unsigned char>(clean[i]));
        const int v1 = base64CharValue(static_cast<unsigned char>(clean[i + 1]));
        const bool pad2 = (clean[i + 2] == '=');
        const bool pad3 = (clean[i + 3] == '=');
        if (v0 < 0 || v1 < 0) return false;
        if (pad2 && !pad3) return false;
        if ((pad2 || pad3) && i != 84) return false;

        const int v2 = pad2 ? 0 : base64CharValue(static_cast<unsigned char>(clean[i + 2]));
        const int v3 = pad3 ? 0 : base64CharValue(static_cast<unsigned char>(clean[i + 3]));
        if (v2 < 0 || v3 < 0) return false;
        // 严格要求末尾填充位为 0，防非规范 Base64
        if (pad2 && (v1 & 0x0F) != 0) return false;

        const uint32_t triple = (static_cast<uint32_t>(v0) << 18) |
                                (static_cast<uint32_t>(v1) << 12) |
                                (static_cast<uint32_t>(v2) << 6) |
                                static_cast<uint32_t>(v3);
        if (outIdx < 64) outBytes[outIdx++] = static_cast<uint8_t>((triple >> 16) & 0xFF);
        if (!pad2 && outIdx < 64) outBytes[outIdx++] = static_cast<uint8_t>((triple >> 8) & 0xFF);
        if (!pad3 && outIdx < 64) outBytes[outIdx++] = static_cast<uint8_t>(triple & 0xFF);
    }
    return outIdx == 64;
}

std::string_view trimSv(std::string_view sv) noexcept {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) sv.remove_suffix(1);
    return sv;
}

}  // namespace

bool verifyEd25519Signature(
    const uint8_t* message,
    size_t messageLen,
    const uint8_t signature[64],
    const uint8_t publicKey[32]) noexcept {
    if (!signature || !publicKey || (messageLen > 0 && !message)) {
        return false;
    }
    // 1. 严格校验 S < L
    if (!isCanonicalScalar(signature + 32)) {
        return false;
    }
    // 2. 解压公钥点 -A
    gf p[4]{}, q[4]{};
    if (unpackneg(q, publicKey) != 0) {
        return false;
    }
    // 3. 计算 h = SHA512(R || A || M) mod L
    u8 h[64]{};
    if (!computeSha512ThreeParts(signature, 32, publicKey, 32, message, messageLen, h)) {
        return false;
    }
    reduce64(h);
    // 4. 计算 R' = [S]B + [h](-A) = [S]B - [h]A，验证 pack(R') == R
    scalarmult(p, q, h);
    scalarbase(q, signature + 32);
    ptAdd(p, q);
    u8 computedR[32]{};
    packPoint(computedR, p);
    return constantTimeEqual32(computedR, signature);
}

bool decodeHex32(std::string_view hex, std::array<uint8_t, 32>& outBytes) noexcept {
    const std::string_view trimmed = trimSv(hex);
    if (trimmed.size() != 64) return false;
    for (size_t i = 0; i < 32; ++i) {
        const int hi = decodeHexNibble(trimmed[2 * i]);
        const int lo = decodeHexNibble(trimmed[2 * i + 1]);
        if (hi < 0 || lo < 0) return false;
        outBytes[i] = static_cast<uint8_t>((hi << 4) | lo);
    }
    return true;
}

bool parseReleaseManifestSignature(
    std::string_view sigFileText,
    ReleaseManifestSignature& outSig,
    std::string& outFailReason) {
    outSig = {};
    outFailReason.clear();

    if (sigFileText.size() >= 3 &&
        static_cast<unsigned char>(sigFileText[0]) == 0xEF &&
        static_cast<unsigned char>(sigFileText[1]) == 0xBB &&
        static_cast<unsigned char>(sigFileText[2]) == 0xBF) {
        sigFileText.remove_prefix(3);
    }

    // 读取首个非空非注释行
    std::string_view line;
    size_t pos = 0;
    while (pos < sigFileText.size()) {
        const size_t nl = sigFileText.find('\n', pos);
        const std::string_view candidate = trimSv(
            (nl == std::string_view::npos) ? sigFileText.substr(pos) : sigFileText.substr(pos, nl - pos));
        pos = (nl == std::string_view::npos) ? sigFileText.size() : (nl + 1);
        if (candidate.empty() || candidate.front() == '#') continue;
        line = candidate;
        break;
    }

    if (line.empty()) {
        outFailReason = "ed25519_sig_empty";
        return false;
    }

    // 按空白切分 3 字段: <scheme> <keyId> <base64>
    std::vector<std::string_view> tokens;
    size_t i = 0;
    while (i < line.size()) {
        while (i < line.size() && std::isspace(static_cast<unsigned char>(line[i]))) ++i;
        if (i >= line.size()) break;
        const size_t start = i;
        while (i < line.size() && !std::isspace(static_cast<unsigned char>(line[i]))) ++i;
        tokens.push_back(line.substr(start, i - start));
        if (tokens.size() > 3) break;
    }

    if (tokens.size() != 3) {
        outFailReason = "ed25519_sig_malformed";
        return false;
    }
    if (tokens[0] != "tools3000-ed25519-v1") {
        outFailReason = "ed25519_scheme_unsupported";
        return false;
    }
    if (tokens[1].empty() || tokens[1].size() > 64) {
        outFailReason = "ed25519_key_invalid";
        return false;
    }

    std::array<uint8_t, 64> sigBytes{};
    if (!decodeBase64Exact64(tokens[2], sigBytes)) {
        outFailReason = "ed25519_sig_decode_failed";
        return false;
    }

    outSig.scheme = std::string(tokens[0]);
    outSig.keyId = std::string(tokens[1]);
    outSig.signatureBytes = sigBytes;
    return true;
}

bool verifyReleaseManifestWithKey(
    std::string_view manifestBytes,
    std::string_view sigFileText,
    std::string_view expectedKeyId,
    std::string_view publicKeyHex,
    std::string& outFailReason) {
    outFailReason.clear();
    if (manifestBytes.empty()) {
        outFailReason = "ed25519_manifest_empty";
        return false;
    }
    ReleaseManifestSignature parsed{};
    if (!parseReleaseManifestSignature(sigFileText, parsed, outFailReason)) {
        return false;
    }
    if (!expectedKeyId.empty() && parsed.keyId != expectedKeyId) {
        outFailReason = "ed25519_key_unknown";
        return false;
    }
    std::array<uint8_t, 32> pubBytes{};
    if (!decodeHex32(publicKeyHex, pubBytes)) {
        outFailReason = "ed25519_pubkey_invalid";
        return false;
    }
    const bool valid = verifyEd25519Signature(
        reinterpret_cast<const uint8_t*>(manifestBytes.data()),
        manifestBytes.size(),
        parsed.signatureBytes.data(),
        pubBytes.data());
    if (!valid) {
        outFailReason = "ed25519_invalid";
        return false;
    }
    return true;
}

bool verifyOfficialReleaseManifest(
    std::string_view manifestBytes,
    std::string_view sigFileText,
    std::string& outMatchedKeyId,
    std::string& outFailReason) {
    outMatchedKeyId.clear();
    outFailReason.clear();
    if (manifestBytes.empty()) {
        outFailReason = "ed25519_manifest_empty";
        return false;
    }
    ReleaseManifestSignature parsed{};
    if (!parseReleaseManifestSignature(sigFileText, parsed, outFailReason)) {
        return false;
    }
    for (const auto& entry : kOfficialReleaseEd25519Keys) {
        if (parsed.keyId == entry.keyId) {
            std::array<uint8_t, 32> pubBytes{};
            if (!decodeHex32(entry.publicKeyHex, pubBytes)) {
                outFailReason = "ed25519_pubkey_invalid";
                return false;
            }
            if (verifyEd25519Signature(
                    reinterpret_cast<const uint8_t*>(manifestBytes.data()),
                    manifestBytes.size(),
                    parsed.signatureBytes.data(),
                    pubBytes.data())) {
                outMatchedKeyId = parsed.keyId;
                return true;
            }
            outFailReason = "ed25519_invalid";
            return false;
        }
    }
    outFailReason = "ed25519_key_unknown";
    return false;
}

}  // namespace tools3000::core
