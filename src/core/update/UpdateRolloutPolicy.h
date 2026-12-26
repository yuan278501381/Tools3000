#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// UpdateRolloutPolicy.h — 双通道更新、零隐私确定性分桶灰度与紧急熔断策略 (纯函数 SSOT)
//
// 职责：
//   1. 零 IO、零 Windows 句柄、纯 C++ 标准库 + JSON 纯函数实现，跨 x64/ARM64 100% 一致；
//   2. 严格 SemVer 2.0（含 -(alpha|beta|rc).N 预发布）解析、归一化与全序比较；
//   3. 基于内置确定性 FIPS 180-4 SHA-256 的客户端本地盲分桶（Zero-PII，种子永不出机）；
//   4. Stable / Staged Rollout / Beta 三源候选与紧急熔断 (halted) 统合裁决；
//   5. 边缘网关 t3k_policy 嵌套载荷白名单校验与候选提取，以及严格回环测试源解析。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UPDATE_UPDATEROLLOUTPOLICY_H
#define TOOLS3000_CORE_UPDATE_UPDATEROLLOUTPOLICY_H

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

namespace rollout_detail {

inline std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

inline std::string toLowerAscii(std::string_view sv) {
    std::string out(sv);
    for (char& ch : out) {
        ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    }
    return out;
}

inline constexpr uint32_t rotr32(uint32_t x, uint32_t n) noexcept {
    return (x >> n) | (x << (32u - n));
}

/// 标准 FIPS 180-4 SHA-256 纯 C++ 实现（零系统依赖、跨架构/跨平台比特级确定性）
inline std::array<uint8_t, 32> computeSha256Bytes(std::string_view input) noexcept {
    static constexpr std::array<uint32_t, 64> kRoundConstants = {
        0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u,
        0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,
        0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u,
        0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,
        0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu,
        0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,
        0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u,
        0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,
        0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u,
        0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,
        0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u,
        0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,
        0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u,
        0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
        0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u,
        0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u,
    };

    std::array<uint32_t, 8> h = {
        0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au,
        0x510e527fu, 0x9b05688cu, 0x1f83d9abu, 0x5be0cd19u,
    };

    auto compressBlock = [&](const uint8_t block[64]) noexcept {
        uint32_t w[64]{};
        for (size_t i = 0; i < 16; ++i) {
            w[i] = (static_cast<uint32_t>(block[i * 4]) << 24) |
                   (static_cast<uint32_t>(block[i * 4 + 1]) << 16) |
                   (static_cast<uint32_t>(block[i * 4 + 2]) << 8) |
                   static_cast<uint32_t>(block[i * 4 + 3]);
        }
        for (size_t i = 16; i < 64; ++i) {
            const uint32_t s0 = rotr32(w[i - 15], 7) ^ rotr32(w[i - 15], 18) ^ (w[i - 15] >> 3);
            const uint32_t s1 = rotr32(w[i - 2], 17) ^ rotr32(w[i - 2], 19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }

        uint32_t a = h[0], b = h[1], c = h[2], d = h[3];
        uint32_t e = h[4], f = h[5], g = h[6], hh = h[7];
        for (size_t i = 0; i < 64; ++i) {
            const uint32_t s1 = rotr32(e, 6) ^ rotr32(e, 11) ^ rotr32(e, 25);
            const uint32_t ch = (e & f) ^ ((~e) & g);
            const uint32_t temp1 = hh + s1 + ch + kRoundConstants[i] + w[i];
            const uint32_t s0 = rotr32(a, 2) ^ rotr32(a, 13) ^ rotr32(a, 22);
            const uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
            const uint32_t temp2 = s0 + maj;

            hh = g;
            g = f;
            f = e;
            e = d + temp1;
            d = c;
            c = b;
            b = a;
            a = temp1 + temp2;
        }
        h[0] += a; h[1] += b; h[2] += c; h[3] += d;
        h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
    };

    const uint8_t* data = reinterpret_cast<const uint8_t*>(input.data());
    const size_t totalLen = input.size();
    size_t offset = 0;
    while (totalLen - offset >= 64) {
        compressBlock(data + offset);
        offset += 64;
    }

    uint8_t tail[64]{};
    const size_t rem = totalLen - offset;
    for (size_t i = 0; i < rem; ++i) {
        tail[i] = data[offset + i];
    }
    tail[rem] = 0x80u;
    if (rem >= 56) {
        compressBlock(tail);
        for (size_t i = 0; i < 64; ++i) tail[i] = 0;
    }
    const uint64_t bitLen = static_cast<uint64_t>(totalLen) * 8ULL;
    for (size_t i = 0; i < 8; ++i) {
        tail[56 + i] = static_cast<uint8_t>((bitLen >> (56u - i * 8u)) & 0xFFu);
    }
    compressBlock(tail);

    std::array<uint8_t, 32> digest{};
    for (size_t i = 0; i < 8; ++i) {
        digest[i * 4] = static_cast<uint8_t>((h[i] >> 24) & 0xFFu);
        digest[i * 4 + 1] = static_cast<uint8_t>((h[i] >> 16) & 0xFFu);
        digest[i * 4 + 2] = static_cast<uint8_t>((h[i] >> 8) & 0xFFu);
        digest[i * 4 + 3] = static_cast<uint8_t>(h[i] & 0xFFu);
    }
    return digest;
}

struct StrictParsedSemVer {
    bool valid = false;
    int major = 0;
    int minor = 0;
    int patch = 0;
    bool isPreRelease = false;
    int preChannelRank = 0; // 1=alpha, 2=beta, 3=rc
    std::string preChannel;
    int preNumber = 0;
    std::string canonical;
};

inline bool parseNonNegIntToken(std::string_view token, int& outVal) noexcept {
    if (token.empty() || token.size() > 6) return false;
    int val = 0;
    for (unsigned char ch : token) {
        if (!std::isdigit(ch)) return false;
        val = val * 10 + (ch - '0');
    }
    outVal = val;
    return true;
}

inline StrictParsedSemVer parseStrictReleaseSemVerParts(std::string_view raw) {
    StrictParsedSemVer out{};
    std::string s = trimAscii(raw);
    if (s.empty() || s.size() > 64) return out;
    if (s.front() == 'v' || s.front() == 'V') {
        s.erase(s.begin());
    }
    if (s.empty()) return out;

    // 严拒路径穿越及任何非 ASCII/控制/特殊字符
    for (unsigned char ch : s) {
        const bool allowed = std::isalnum(ch) || ch == '.' || ch == '-';
        if (!allowed) return out;
    }
    if (s.find("..") != std::string::npos) return out;

    std::string_view sv(s);
    const size_t dashPos = sv.find('-');
    const std::string_view corePart = (dashPos == std::string_view::npos) ? sv : sv.substr(0, dashPos);
    const std::string_view prePart = (dashPos == std::string_view::npos) ? std::string_view{} : sv.substr(dashPos + 1);

    // 严格校验核心段 X.Y.Z
    const size_t dot1 = corePart.find('.');
    if (dot1 == std::string_view::npos) return out;
    const size_t dot2 = corePart.find('.', dot1 + 1);
    if (dot2 == std::string_view::npos) return out;
    if (corePart.find('.', dot2 + 1) != std::string_view::npos) return out;

    if (!parseNonNegIntToken(corePart.substr(0, dot1), out.major) ||
        !parseNonNegIntToken(corePart.substr(dot1 + 1, dot2 - dot1 - 1), out.minor) ||
        !parseNonNegIntToken(corePart.substr(dot2 + 1), out.patch)) {
        return out;
    }

    out.canonical = std::to_string(out.major) + "." +
                    std::to_string(out.minor) + "." +
                    std::to_string(out.patch);

    if (dashPos != std::string_view::npos) {
        if (prePart.empty() || prePart.find('-') != std::string_view::npos) return StrictParsedSemVer{};
        const size_t preDot = prePart.find('.');
        if (preDot == std::string_view::npos || prePart.find('.', preDot + 1) != std::string_view::npos) {
            return StrictParsedSemVer{};
        }
        const std::string chanLower = toLowerAscii(prePart.substr(0, preDot));
        int rank = 0;
        if (chanLower == "alpha") rank = 1;
        else if (chanLower == "beta") rank = 2;
        else if (chanLower == "rc") rank = 3;
        else return StrictParsedSemVer{};

        int num = 0;
        if (!parseNonNegIntToken(prePart.substr(preDot + 1), num)) {
            return StrictParsedSemVer{};
        }
        out.isPreRelease = true;
        out.preChannelRank = rank;
        out.preChannel = chanLower;
        out.preNumber = num;
        out.canonical += "-" + chanLower + "." + std::to_string(num);
    }

    out.valid = true;
    return out;
}

}  // namespace rollout_detail

/// 严格 SemVer（含预发布）校验与小写归一化：
/// 仅允许 `X.Y.Z` 与 `X.Y.Z-(alpha|beta|rc).N`（允许可选前导 v/V），严拒非法字符与路径穿越。
inline std::string parseStrictReleaseSemVer(std::string_view raw) {
    const auto parsed = rollout_detail::parseStrictReleaseSemVerParts(raw);
    return parsed.valid ? parsed.canonical : std::string{};
}

/// 规范化版本标签（成功解析则输出 `v<canonical>`，否则输出空串）
inline std::string normalizeStrictReleaseTag(std::string_view raw) {
    const std::string ver = parseStrictReleaseSemVer(raw);
    return ver.empty() ? std::string{} : ("v" + ver);
}

inline bool isStrictPreReleaseSemVer(std::string_view raw) noexcept {
    try {
        const auto parsed = rollout_detail::parseStrictReleaseSemVerParts(raw);
        return parsed.valid && parsed.isPreRelease;
    } catch (...) {
        return false;
    }
}

/// 严格 SemVer 2.0 比较（返回 -1 / 0 / +1；无效版本号排在有效版本号之后/返回 0）
inline int compareStrictReleaseSemVer(std::string_view lhsRaw, std::string_view rhsRaw) noexcept {
    try {
        const auto l = rollout_detail::parseStrictReleaseSemVerParts(lhsRaw);
        const auto r = rollout_detail::parseStrictReleaseSemVerParts(rhsRaw);
        if (!l.valid || !r.valid) return 0;
        if (l.major != r.major) return (l.major > r.major) ? 1 : -1;
        if (l.minor != r.minor) return (l.minor > r.minor) ? 1 : -1;
        if (l.patch != r.patch) return (l.patch > r.patch) ? 1 : -1;
        if (!l.isPreRelease && !r.isPreRelease) return 0;
        if (!l.isPreRelease && r.isPreRelease) return 1;
        if (l.isPreRelease && !r.isPreRelease) return -1;
        if (l.preChannelRank != r.preChannelRank) return (l.preChannelRank > r.preChannelRank) ? 1 : -1;
        if (l.preNumber != r.preNumber) return (l.preNumber > r.preNumber) ? 1 : -1;
        return 0;
    } catch (...) {
        return 0;
    }
}

inline bool isNewerStrictReleaseSemVer(std::string_view candidate, std::string_view current) noexcept {
    return compareStrictReleaseSemVer(candidate, current) > 0;
}

/// 校验本地持久化 rolloutSeed 格式（严格 32 位小写十六进制字符串）
inline bool isValidLocalRolloutSeed(std::string_view seed) noexcept {
    if (seed.size() != 32) return false;
    for (unsigned char ch : seed) {
        const bool isHex = (ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'f');
        if (!isHex) return false;
    }
    return true;
}

/// 客户端本地确定性盲分桶（Zero-PII）：
/// 计算 SHA256(localSeed + ":" + canonicalTargetTag) 前 4 字节大端无符号整数 mod 100，返回 [0, 99]。
inline int computeRolloutBucket(std::string_view localSeed, std::string_view targetTag) noexcept {
    try {
        std::string canonicalTag = normalizeStrictReleaseTag(targetTag);
        if (canonicalTag.empty()) {
            canonicalTag = rollout_detail::toLowerAscii(rollout_detail::trimAscii(targetTag));
        }
        std::string material;
        material.reserve(localSeed.size() + 1 + canonicalTag.size());
        material.append(localSeed);
        material.push_back(':');
        material.append(canonicalTag);

        const auto digest = rollout_detail::computeSha256Bytes(material);
        const uint32_t prefix = (static_cast<uint32_t>(digest[0]) << 24) |
                                (static_cast<uint32_t>(digest[1]) << 16) |
                                (static_cast<uint32_t>(digest[2]) << 8) |
                                static_cast<uint32_t>(digest[3]);
        return static_cast<int>(prefix % 100u);
    } catch (...) {
        return 99;
    }
}

/// 单个通道发布候选元数据（Stable / Rollout / Beta 共用契约）
struct ReleaseCandidateMeta {
    std::string tagName;
    std::string rawJson;
    std::string releaseUrl;
    bool isPreRelease = false;
    bool halted = false;
    std::string haltReason;
    int percent = 100; // 仅 rollout 使用，范围 [0, 100]
};

/// 双通道 + 灰度 + 熔断策略输入
struct ReleaseSelectionInput {
    std::string currentVersion;
    bool receiveBetaUpdates = false;
    bool isManualCheck = false;
    std::string localRolloutSeed;
    ReleaseCandidateMeta stable;
    ReleaseCandidateMeta rollout;
    ReleaseCandidateMeta beta;
    std::vector<std::string> extraHaltedTags;
};

/// 双通道 + 灰度 + 熔断策略裁决结果
struct ReleaseSelectionResult {
    bool hasSelection = false;
    std::string selectedJson;
    std::string selectedTag;
    std::string selectedSource; // "stable" | "rollout" | "beta" | ""
    bool rolloutActive = false;
    bool rolloutDeferred = false;
    int rolloutPercent = 0;
    bool rolloutHalted = false;
    std::string rolloutHaltReason;
    std::vector<std::string> haltedTags;
    std::string stableTag;
    std::string stableReleaseUrl;
};

inline bool isTagInNormalizedList(
    std::string_view tag,
    const std::vector<std::string>& normalizedTags) {
    const std::string norm = normalizeStrictReleaseTag(tag);
    if (norm.empty()) return false;
    for (const auto& item : normalizedTags) {
        if (normalizeStrictReleaseTag(item) == norm) {
            return true;
        }
    }
    return false;
}

/// 双通道 + 灰度放量 + 紧急熔断纯函数裁决器（SSOT）
inline ReleaseSelectionResult evaluateReleaseSelectionPolicy(const ReleaseSelectionInput& input) {
    ReleaseSelectionResult result{};

    auto pushHaltedTag = [&](std::string_view rawTag) {
        const std::string norm = normalizeStrictReleaseTag(rawTag);
        if (!norm.empty() && !isTagInNormalizedList(norm, result.haltedTags)) {
            result.haltedTags.push_back(norm);
        }
    };

    for (const auto& t : input.extraHaltedTags) {
        pushHaltedTag(t);
    }

    // 规则 1：任意候选处于 halted == true 时绝对禁止选中，并登记入 haltedTags（供立即撤销本地就绪包）
    if (input.stable.halted) {
        pushHaltedTag(input.stable.tagName);
    }
    if (input.rollout.halted) {
        pushHaltedTag(input.rollout.tagName);
        result.rolloutHalted = true;
        result.rolloutHaltReason = input.rollout.haltReason;
        result.rolloutPercent = std::clamp(input.rollout.percent, 0, 100);
        result.rolloutActive = false;
    }
    if (input.beta.halted) {
        pushHaltedTag(input.beta.tagName);
    }

    auto isCandidateUsable = [&](const ReleaseCandidateMeta& c) -> bool {
        if (c.halted || c.rawJson.empty()) return false;
        const std::string normTag = normalizeStrictReleaseTag(c.tagName);
        if (normTag.empty()) return false;
        if (isTagInNormalizedList(normTag, result.haltedTags)) return false;
        return true;
    };

    struct ApprovedCandidate {
        std::string source;
        std::string normTag;
        std::string rawJson;
    };
    std::vector<ApprovedCandidate> approved;

    // 规则 2：stable 只要有效且未熔断，始终作为保底候选，并记录稳定版元信息
    if (!input.stable.halted && !input.stable.tagName.empty()) {
        const std::string stableNorm = normalizeStrictReleaseTag(input.stable.tagName);
        if (!stableNorm.empty() && !isTagInNormalizedList(stableNorm, result.haltedTags)) {
            result.stableTag = stableNorm;
            result.stableReleaseUrl = input.stable.releaseUrl;
        }
    }
    if (isCandidateUsable(input.stable)) {
        approved.push_back(ApprovedCandidate{
            "stable",
            normalizeStrictReleaseTag(input.stable.tagName),
            input.stable.rawJson,
        });
    }

    // 规则 3：rollout 有效且未熔断时的分阶段放量裁决
    if (isCandidateUsable(input.rollout)) {
        const std::string rolloutNorm = normalizeStrictReleaseTag(input.rollout.tagName);
        const int pct = std::clamp(input.rollout.percent, 0, 100);
        result.rolloutPercent = pct;
        result.rolloutActive = (pct > 0 && pct < 100);

        const bool betaGraduation =
            isStrictPreReleaseSemVer(input.currentVersion) &&
            isNewerStrictReleaseSemVer(rolloutNorm, input.currentVersion);

        bool allowRollout = false;
        if (betaGraduation) {
            allowRollout = true;
        } else if (pct >= 100) {
            allowRollout = true;
        } else if (pct > 0 && input.isManualCheck) {
            allowRollout = true;
        } else if (pct > 0 && computeRolloutBucket(input.localRolloutSeed, rolloutNorm) < pct) {
            allowRollout = true;
        }

        if (allowRollout) {
            approved.push_back(ApprovedCandidate{"rollout", rolloutNorm, input.rollout.rawJson});
        } else {
            result.rolloutDeferred = true;
        }
    }

    // 规则 4：beta 仅在 receiveBetaUpdates == true 且未熔断时放行（关闭后温和停留等待正式版毕业）
    if (input.receiveBetaUpdates && isCandidateUsable(input.beta)) {
        approved.push_back(ApprovedCandidate{
            "beta",
            normalizeStrictReleaseTag(input.beta.tagName),
            input.beta.rawJson,
        });
    }

    // 规则 5：在所有获准候选中按 SemVer 2.0 选出最高版本（同版本保持先入优先级 stable > rollout > beta）
    const ApprovedCandidate* best = nullptr;
    for (const auto& cand : approved) {
        if (!best || compareStrictReleaseSemVer(cand.normTag, best->normTag) > 0) {
            best = &cand;
        }
    }
    if (best) {
        result.hasSelection = true;
        result.selectedJson = best->rawJson;
        result.selectedTag = best->normTag;
        result.selectedSource = best->source;
    }
    return result;
}

/// 便捷位置参数重载
inline ReleaseSelectionResult evaluateReleaseSelectionPolicy(
    std::string_view currentVersion,
    bool receiveBetaUpdates,
    bool isManualCheck,
    std::string_view localRolloutSeed,
    const ReleaseCandidateMeta& stable,
    const ReleaseCandidateMeta& rollout,
    const ReleaseCandidateMeta& beta) {
    ReleaseSelectionInput in{};
    in.currentVersion = std::string(currentVersion);
    in.receiveBetaUpdates = receiveBetaUpdates;
    in.isManualCheck = isManualCheck;
    in.localRolloutSeed = std::string(localRolloutSeed);
    in.stable = stable;
    in.rollout = rollout;
    in.beta = beta;
    return evaluateReleaseSelectionPolicy(in);
}

/// 严格校验并解析回环测试服务器 Origin（仅允许 http://127.0.0.1:<port> 或 http://localhost:<port>）
inline bool parseStrictLoopbackTestOrigin(
    std::string_view rawUrl,
    std::string& outHost,
    uint16_t& outPort,
    std::string& outCanonicalOrigin) noexcept {
    try {
        outHost.clear();
        outPort = 0;
        outCanonicalOrigin.clear();
        std::string s = rollout_detail::trimAscii(rawUrl);
        while (!s.empty() && s.back() == '/') {
            s.pop_back();
        }
        const std::string low = rollout_detail::toLowerAscii(s);
        constexpr std::string_view kHttpPrefix = "http://";
        if (low.rfind(kHttpPrefix, 0) != 0) return false;
        const std::string_view authority = std::string_view(low).substr(kHttpPrefix.size());
        if (authority.empty() ||
            authority.find('/') != std::string_view::npos ||
            authority.find('?') != std::string_view::npos ||
            authority.find('#') != std::string_view::npos ||
            authority.find('@') != std::string_view::npos) {
            return false;
        }
        const size_t colon = authority.rfind(':');
        if (colon == std::string_view::npos || colon == 0 || colon + 1 >= authority.size()) {
            return false;
        }
        const std::string_view host = authority.substr(0, colon);
        if (host != "127.0.0.1" && host != "localhost") {
            return false;
        }
        const std::string_view portStr = authority.substr(colon + 1);
        if (portStr.size() > 5) return false;
        uint32_t portNum = 0;
        for (unsigned char ch : portStr) {
            if (!std::isdigit(ch)) return false;
            portNum = portNum * 10u + static_cast<uint32_t>(ch - '0');
        }
        if (portNum == 0 || portNum > 65535u) return false;

        outHost = std::string(host);
        outPort = static_cast<uint16_t>(portNum);
        outCanonicalOrigin = "http://" + outHost + ":" + std::to_string(outPort);
        return true;
    } catch (...) {
        return false;
    }
}

/// 校验单个网关 Release JSON 对象（支持顶层及 t3k_policy 嵌套 release，兼容 X.Y.Z-(alpha|beta|rc).N）
template <typename OfficialDlPred, typename MirrorDlPred, typename HtmlUrlPred>
inline bool validateGatewayReleaseObject(
    const nlohmann::json& obj,
    bool requireExplicitGatewayField,
    OfficialDlPred&& isAllowedDownloadUrl,
    MirrorDlPred&& isAllowedMirrorUrl,
    HtmlUrlPred&& isAllowedHtmlUrl,
    std::string_view expectedMirrorOrigin) {
    if (!obj.is_object()) return false;
    if (obj.contains("gateway")) {
        if (!obj["gateway"].is_string() || obj["gateway"].get<std::string>() != "tools3000-api") {
            return false;
        }
    } else if (requireExplicitGatewayField) {
        return false;
    }

    const std::string tagName = obj.value("tag_name", "");
    if (parseStrictReleaseSemVer(tagName).empty()) return false;

    const std::string htmlUrl = rollout_detail::trimAscii(obj.value("html_url", ""));
    if (!isAllowedHtmlUrl(htmlUrl)) return false;

    const std::string mirrorOrigin = rollout_detail::toLowerAscii(
        rollout_detail::trimAscii(obj.value("mirror_origin", "")));
    if (!mirrorOrigin.empty() && mirrorOrigin != expectedMirrorOrigin) {
        return false;
    }

    if (obj.contains("assets")) {
        if (!obj["assets"].is_array()) return false;
        for (const auto& asset : obj["assets"]) {
            if (!asset.is_object()) return false;
            const std::string dlUrl = asset.value("browser_download_url", "");
            if (!dlUrl.empty() && !isAllowedDownloadUrl(dlUrl)) {
                return false;
            }
            const std::string mirrorUrl = asset.value("mirror_download_url", "");
            if (!mirrorUrl.empty() && !isAllowedMirrorUrl(mirrorUrl)) {
                return false;
            }
        }
    }
    return true;
}

/// 校验完整网关响应文档（包含顶层 release 与可选 t3k_policy.stable / rollout / beta 嵌套校验）
template <typename OfficialDlPred, typename MirrorDlPred, typename HtmlUrlPred>
inline bool validateGatewayPayloadDocument(
    const nlohmann::json& doc,
    OfficialDlPred&& isAllowedDownloadUrl,
    MirrorDlPred&& isAllowedMirrorUrl,
    HtmlUrlPred&& isAllowedHtmlUrl,
    std::string_view expectedMirrorOrigin) {
    if (!validateGatewayReleaseObject(
            doc,
            /*requireExplicitGatewayField=*/true,
            isAllowedDownloadUrl,
            isAllowedMirrorUrl,
            isAllowedHtmlUrl,
            expectedMirrorOrigin)) {
        return false;
    }

    if (!doc.contains("t3k_policy") || doc["t3k_policy"].is_null()) {
        return true;
    }
    const auto& policy = doc["t3k_policy"];
    if (!policy.is_object()) return false;

    auto validatePolicyBranch = [&](const char* key) -> bool {
        if (!policy.contains(key) || policy[key].is_null()) return true;
        const auto& branch = policy[key];
        if (!branch.is_object()) return false;
        const std::string targetTag =
            (branch.contains("targetTag") && branch["targetTag"].is_string())
                ? branch["targetTag"].get<std::string>()
                : ((branch.contains("target_tag") && branch["target_tag"].is_string())
                       ? branch["target_tag"].get<std::string>()
                       : ((branch.contains("tag_name") && branch["tag_name"].is_string())
                              ? branch["tag_name"].get<std::string>()
                              : std::string{}));
        if (!targetTag.empty() && parseStrictReleaseSemVer(targetTag).empty()) {
            return false;
        }
        if (branch.contains("release") && !branch["release"].is_null()) {
            if (!validateGatewayReleaseObject(
                    branch["release"],
                    /*requireExplicitGatewayField=*/false,
                    isAllowedDownloadUrl,
                    isAllowedMirrorUrl,
                    isAllowedHtmlUrl,
                    expectedMirrorOrigin)) {
                return false;
            }
            if (!targetTag.empty()) {
                const std::string relTag = branch["release"].value("tag_name", "");
                if (normalizeStrictReleaseTag(targetTag) != normalizeStrictReleaseTag(relTag)) {
                    return false;
                }
            }
        }
        return true;
    };

    if (!validatePolicyBranch("stable")) return false;
    if (!validatePolicyBranch("rollout")) return false;
    if (!validatePolicyBranch("beta")) return false;
    return true;
}

/// 从已通过信任校验的网关响应 JSON 中提取三通道候选元数据（兼容旧版无 t3k_policy 响应）
inline void extractGatewayPolicyCandidates(
    const nlohmann::json& doc,
    ReleaseCandidateMeta& outStable,
    ReleaseCandidateMeta& outRollout,
    ReleaseCandidateMeta& outBeta,
    std::vector<std::string>& outExtraHaltedTags) {
    outStable = ReleaseCandidateMeta{};
    outRollout = ReleaseCandidateMeta{};
    outBeta = ReleaseCandidateMeta{};
    outExtraHaltedTags.clear();

    auto fillFromReleaseObj = [](const nlohmann::json& rel, ReleaseCandidateMeta& dst) {
        if (!rel.is_object()) return;
        const std::string tag = rel.value("tag_name", "");
        if (dst.tagName.empty() && !tag.empty()) dst.tagName = tag;
        if (dst.releaseUrl.empty()) dst.releaseUrl = rel.value("html_url", "");
        dst.isPreRelease = rel.value("prerelease", false) || isStrictPreReleaseSemVer(dst.tagName);
        dst.rawJson = rel.dump();
    };

    auto parseBranchMeta = [&](const nlohmann::json& branch, ReleaseCandidateMeta& dst, bool defaultPreRelease) {
        if (!branch.is_object()) return;
        if (branch.contains("targetTag") && branch["targetTag"].is_string()) {
            dst.tagName = branch["targetTag"].get<std::string>();
        } else if (branch.contains("target_tag") && branch["target_tag"].is_string()) {
            dst.tagName = branch["target_tag"].get<std::string>();
        } else if (branch.contains("tag_name") && branch["tag_name"].is_string()) {
            dst.tagName = branch["tag_name"].get<std::string>();
        }
        dst.halted = branch.value("halted", false);
        if (branch.contains("halt_reason") && branch["halt_reason"].is_string()) {
            dst.haltReason = branch["halt_reason"].get<std::string>();
        } else if (branch.contains("haltReason") && branch["haltReason"].is_string()) {
            dst.haltReason = branch["haltReason"].get<std::string>();
        }
        if (branch.contains("percent") && branch["percent"].is_number_integer()) {
            dst.percent = branch["percent"].get<int>();
        } else if (branch.contains("rollout_percent") && branch["rollout_percent"].is_number_integer()) {
            dst.percent = branch["rollout_percent"].get<int>();
        }
        dst.isPreRelease = defaultPreRelease || isStrictPreReleaseSemVer(dst.tagName);
        if (branch.contains("release") && branch["release"].is_object()) {
            fillFromReleaseObj(branch["release"], dst);
        }
    };

    // 顶层作为兼容基线（剥离 t3k_policy 防止重复嵌套）
    nlohmann::json topRelease = doc;
    topRelease.erase("t3k_policy");
    const bool topIsPre = topRelease.value("prerelease", false) ||
                          isStrictPreReleaseSemVer(topRelease.value("tag_name", ""));

    if (!doc.contains("t3k_policy") || !doc["t3k_policy"].is_object()) {
        if (topIsPre) {
            fillFromReleaseObj(topRelease, outBeta);
        } else {
            fillFromReleaseObj(topRelease, outStable);
        }
        return;
    }

    const auto& policy = doc["t3k_policy"];
    if (policy.contains("stable") && policy["stable"].is_object()) {
        parseBranchMeta(policy["stable"], outStable, /*defaultPreRelease=*/false);
        if (outStable.rawJson.empty() && !topIsPre) {
            fillFromReleaseObj(topRelease, outStable);
        }
    } else if (!topIsPre) {
        fillFromReleaseObj(topRelease, outStable);
    }

    if (policy.contains("rollout") && policy["rollout"].is_object()) {
        parseBranchMeta(policy["rollout"], outRollout, /*defaultPreRelease=*/false);
    }
    if (policy.contains("beta") && policy["beta"].is_object()) {
        parseBranchMeta(policy["beta"], outBeta, /*defaultPreRelease=*/true);
    }

    auto appendHaltedArray = [&](const char* fieldName) {
        if (policy.contains(fieldName) && policy[fieldName].is_array()) {
            for (const auto& item : policy[fieldName]) {
                if (item.is_string()) {
                    const std::string norm = normalizeStrictReleaseTag(item.get<std::string>());
                    if (!norm.empty()) outExtraHaltedTags.push_back(norm);
                }
            }
        }
    };
    appendHaltedArray("halted_tags");
    appendHaltedArray("haltedTags");
}

/// 宽松文本中提取首个 SemVer 2.0（含可选 -(alpha|beta|rc).N），供发布标题/文件名/版本比较共用
struct ParsedSemVer {
    std::vector<int> numeric;
    bool isPreRelease = false;
    int preChannelRank = 0; // 1 = alpha, 2 = beta, 3 = rc
    std::string preChannel;
    int preNumber = 0;
    std::string canonical;
};

inline int preReleaseChannelRank(std::string_view channelLower) noexcept {
    if (channelLower == "alpha") return 1;
    if (channelLower == "beta") return 2;
    if (channelLower == "rc") return 3;
    return 0;
}

inline ParsedSemVer parseSemVerFull(std::string_view input) {
    ParsedSemVer out{};
    if (input.empty()) return out;
    size_t i = 0;
    while (i < input.size()) {
        if (std::isdigit(static_cast<unsigned char>(input[i]))) {
            const size_t start = i;
            size_t end = i;
            while (end < input.size() &&
                   (std::isdigit(static_cast<unsigned char>(input[end])) || input[end] == '.')) {
                ++end;
            }
            while (end > start && input[end - 1] == '.') {
                --end;
            }
            const std::string numericStr(input.substr(start, end - start));
            std::vector<int> parts;
            size_t pStart = 0;
            bool ok = !numericStr.empty();
            while (ok && pStart < numericStr.size()) {
                const size_t pEnd = numericStr.find('.', pStart);
                const std::string part = numericStr.substr(pStart, pEnd - pStart);
                if (part.empty() || !std::all_of(part.begin(), part.end(), [](unsigned char ch) {
                        return std::isdigit(ch) != 0;
                    })) {
                    ok = false;
                    break;
                }
                try {
                    parts.push_back(std::stoi(part));
                } catch (...) {
                    ok = false;
                    break;
                }
                if (pEnd == std::string::npos) break;
                pStart = pEnd + 1;
            }
            if (ok && !parts.empty()) {
                out.numeric = std::move(parts);
                out.canonical = numericStr;

                // 严格识别标准预发布后缀: -(alpha|beta|rc).<digits>（不误吞 -Setup/-win-x64 等构建标识）
                if (end < input.size() && input[end] == '-') {
                    size_t chStart = end + 1;
                    size_t chEnd = chStart;
                    while (chEnd < input.size() &&
                           std::isalpha(static_cast<unsigned char>(input[chEnd]))) {
                        ++chEnd;
                    }
                    const std::string chanLower =
                        rollout_detail::toLowerAscii(input.substr(chStart, chEnd - chStart));
                    const int rank = preReleaseChannelRank(chanLower);
                    if (rank > 0 && chEnd < input.size() && input[chEnd] == '.') {
                        size_t numStart = chEnd + 1;
                        size_t numEnd = numStart;
                        while (numEnd < input.size() &&
                               std::isdigit(static_cast<unsigned char>(input[numEnd]))) {
                            ++numEnd;
                        }
                        if (numEnd > numStart) {
                            try {
                                out.preNumber =
                                    std::stoi(std::string(input.substr(numStart, numEnd - numStart)));
                                out.isPreRelease = true;
                                out.preChannelRank = rank;
                                out.preChannel = chanLower;
                                out.canonical += "-" + chanLower + "." + std::to_string(out.preNumber);
                            } catch (...) {
                            }
                        }
                    }
                }
                return out;
            }
            i = end;
        } else {
            ++i;
        }
    }
    return out;
}

inline std::string extractVersionString(const std::string& input) {
    return parseSemVerFull(input).canonical;
}

inline std::vector<int> parseVersion(std::string version) {
    return parseSemVerFull(version).numeric;
}

inline std::string normalizeVersionTag(std::string_view raw) {
    const std::string extracted = extractVersionString(std::string(raw));
    if (!extracted.empty()) {
        return "v" + extracted;
    }
    return rollout_detail::trimAscii(raw);
}

inline std::string parseStrictSemVerString(std::string_view raw) {
    std::string trimmed = rollout_detail::trimAscii(raw);
    if (trimmed.empty()) return {};
    if (trimmed.front() == 'v' || trimmed.front() == 'V') {
        trimmed.erase(trimmed.begin());
    }
    if (trimmed.empty() || trimmed.size() > 64) return {};
    if (!std::isdigit(static_cast<unsigned char>(trimmed.front())) ||
        !std::isdigit(static_cast<unsigned char>(trimmed.back()))) {
        return {};
    }
    bool hasDot = false;
    bool prevDot = false;
    for (unsigned char ch : trimmed) {
        if (ch == '.') {
            if (prevDot) return {};
            hasDot = true;
            prevDot = true;
        } else if (std::isdigit(ch)) {
            prevDot = false;
        } else {
            return {};
        }
    }
    if (!hasDot) return {};
    if (parseVersion(trimmed).size() < 2) return {};
    return trimmed;
}

inline bool isSameVersionTag(std::string_view left, std::string_view right) {
    const std::string normLeft = normalizeVersionTag(left);
    const std::string normRight = normalizeVersionTag(right);
    return !normLeft.empty() && normLeft == normRight;
}

inline bool isNewerSemVerFull(std::string_view candidate, std::string_view current) {
    auto left = parseSemVerFull(candidate);
    auto right = parseSemVerFull(current);
    if (left.numeric.empty() || right.numeric.empty()) return false;

    const size_t count = (std::max)(left.numeric.size(), right.numeric.size());
    left.numeric.resize(count, 0);
    right.numeric.resize(count, 0);
    if (left.numeric != right.numeric) {
        return left.numeric > right.numeric;
    }
    if (!left.isPreRelease && !right.isPreRelease) return false;
    if (!left.isPreRelease && right.isPreRelease) return true;
    if (left.isPreRelease && !right.isPreRelease) return false;
    if (left.preChannelRank != right.preChannelRank) {
        return left.preChannelRank > right.preChannelRank;
    }
    return left.preNumber > right.preNumber;
}

inline std::string selectBestReleaseJsonFromListPure(
    std::string_view releasesArrayJson,
    bool includePreReleases,
    size_t maxResponseBytes) {
    if (releasesArrayJson.empty() || releasesArrayJson.size() > maxResponseBytes) {
        return {};
    }
    try {
        const auto list = nlohmann::json::parse(releasesArrayJson);
        if (!list.is_array()) return {};
        const nlohmann::json* best = nullptr;
        std::string bestVersion;
        for (const auto& item : list) {
            if (!item.is_object() || item.value("draft", false)) continue;
            const std::string tagName = item.value("tag_name", "");
            const std::string releaseName = item.value("name", "");
            std::string ver = extractVersionString(tagName);
            if (ver.empty()) ver = extractVersionString(releaseName);
            if (ver.empty()) continue;

            const bool isPre = item.value("prerelease", false) || parseSemVerFull(ver).isPreRelease;
            if (isPre && !includePreReleases) continue;

            if (!best || isNewerSemVerFull(ver, bestVersion)) {
                best = &item;
                bestVersion = std::move(ver);
            }
        }
        return best ? best->dump() : std::string{};
    } catch (...) {
        return {};
    }
}

inline std::string parseReleaseTagFromRedirectLocationPure(std::string_view location) {
    std::string cleaned = rollout_detail::trimAscii(location);
    if (cleaned.empty()) return {};
    const size_t cutPos = cleaned.find_first_of("?#");
    if (cutPos != std::string::npos) cleaned.erase(cutPos);
    while (!cleaned.empty() && cleaned.back() == '/') cleaned.pop_back();
    if (cleaned.empty()) return {};

    const std::string low = rollout_detail::toLowerAscii(cleaned);
    constexpr std::string_view kFullPrefix =
        "https://github.com/yuan278501381/tools3000/releases/tag/";
    constexpr std::string_view kRelPrefix =
        "/yuan278501381/tools3000/releases/tag/";

    size_t tagStart = std::string::npos;
    if (low.rfind(kFullPrefix, 0) == 0) tagStart = kFullPrefix.size();
    else if (low.rfind(kRelPrefix, 0) == 0) tagStart = kRelPrefix.size();
    else return {};

    const std::string_view tagSegment = std::string_view(cleaned).substr(tagStart);
    if (tagSegment.empty() ||
        tagSegment.find('/') != std::string_view::npos ||
        tagSegment.find('\\') != std::string_view::npos) {
        return {};
    }
    return parseStrictSemVerString(tagSegment);
}

inline std::string parseLatestVersionFromScoopManifestPure(
    std::string_view manifestJson,
    size_t maxManifestBytes) {
    if (manifestJson.empty() || manifestJson.size() > maxManifestBytes) return {};
    if (manifestJson.size() >= 3 &&
        static_cast<unsigned char>(manifestJson[0]) == 0xEF &&
        static_cast<unsigned char>(manifestJson[1]) == 0xBB &&
        static_cast<unsigned char>(manifestJson[2]) == 0xBF) {
        manifestJson.remove_prefix(3);
    }
    const auto parsed = nlohmann::json::parse(manifestJson.begin(), manifestJson.end(), nullptr, false);
    if (parsed.is_discarded() || !parsed.is_object()) return {};
    const auto it = parsed.find("version");
    if (it == parsed.end() || !it->is_string()) return {};
    return parseStrictSemVerString(it->get<std::string>());
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UPDATE_UPDATEROLLOUTPOLICY_H
