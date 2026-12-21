// ─────────────────────────────────────────────────────────────────────────────
// UpdateAssetVerification.cpp — 更新包 SHA-256 哈希计算、清单解析与单调信任验签子模块
//
// 职责：
//   从 UpdateChecker.cpp 中独立拆出「资产完整性校验 / SHA256SUMS.txt 抽取 /
//   Ed25519 + Authenticode 单调信任棘轮决策 / 发布说明截断」高内聚逻辑，
//   保证 UpdateChecker.cpp 专注状态机、镜像测速与流式下载。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/update/UpdateChecker.h"
#include "core/update/UpdateTrustPolicy.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <wincrypt.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <string>
#include <string_view>

namespace tools3000::core {
namespace {

constexpr uint64_t kMaxUpdateAssetBytes = 512ULL * 1024ULL * 1024ULL;

std::string trimAsciiLocal(std::string_view s) {
    size_t start = 0;
    while (start < s.size() && std::isspace(static_cast<unsigned char>(s[start]))) {
        ++start;
    }
    size_t end = s.size();
    while (end > start && std::isspace(static_cast<unsigned char>(s[end - 1]))) {
        --end;
    }
    return std::string(s.substr(start, end - start));
}

std::string toLowerAsciiLocal(std::string_view s) {
    std::string out(s);
    for (char& ch : out) {
        ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    }
    return out;
}

bool computeFileSha256HexLocal(const std::filesystem::path& filePath, std::string& outHex) {
    std::ifstream file(filePath, std::ios::binary);
    if (!file) return false;

    HCRYPTPROV hProv = 0;
    HCRYPTHASH hHash = 0;
    if (!CryptAcquireContextW(&hProv, nullptr, nullptr, PROV_RSA_AES, CRYPT_VERIFYCONTEXT)) {
        return false;
    }
    auto cleanup = [&]() {
        if (hHash) CryptDestroyHash(hHash);
        if (hProv) CryptReleaseContext(hProv, 0);
    };
    if (!CryptCreateHash(hProv, CALG_SHA_256, 0, 0, &hHash)) {
        cleanup();
        return false;
    }

    std::array<char, 65536> buf{};
    while (file) {
        file.read(buf.data(), static_cast<std::streamsize>(buf.size()));
        const std::streamsize n = file.gcount();
        if (n > 0) {
            if (!CryptHashData(hHash, reinterpret_cast<const BYTE*>(buf.data()),
                               static_cast<DWORD>(n), 0)) {
                cleanup();
                return false;
            }
        }
    }

    BYTE digest[32] = {};
    DWORD digestLen = sizeof(digest);
    if (!CryptGetHashParam(hHash, HP_HASHVAL, digest, &digestLen, 0) || digestLen != 32) {
        cleanup();
        return false;
    }
    cleanup();

    static constexpr char kHex[] = "0123456789abcdef";
    outHex.clear();
    outHex.reserve(64);
    for (BYTE b : digest) {
        outHex.push_back(kHex[(b >> 4) & 0x0Fu]);
        outHex.push_back(kHex[b & 0x0Fu]);
    }
    return true;
}

}  // namespace

bool UpdateChecker::verifyDownloadedAssetWithPolicy(
    const std::filesystem::path& filePath,
    std::string_view assetName,
    std::string_view expectedSha256Hex,
    bool requireSignature,
    bool ed25519SigPresent,
    bool ed25519SigValid,
    std::string_view ed25519FailReason,
    std::string& outFailReason,
    std::string& outDetail,
    bool& outTerminalFailure,
    std::string* outTrustMode,
    const std::filesystem::path& referenceHostPath) {
    outFailReason.clear();
    outDetail.clear();
    outTerminalFailure = false;
    if (outTrustMode) outTrustMode->clear();

    std::error_code ec;
    if (!std::filesystem::is_regular_file(filePath, ec) || ec) {
        outFailReason = "fileMissing";
        outDetail = "file_missing";
        return false;
    }
    const uint64_t fileSize = std::filesystem::file_size(filePath, ec);
    if (ec || fileSize == 0 || fileSize > kMaxUpdateAssetBytes) {
        outFailReason = (fileSize > kMaxUpdateAssetBytes) ? "fileTooLarge" : "emptyFile";
        outDetail = outFailReason;
        return false;
    }

    UpdateTrustPolicyInput policyIn{};
    const std::string lowName = toLowerAsciiLocal(trimAsciiLocal(assetName));
    policyIn.isExe = lowName.ends_with(".exe") ||
                     (_wcsicmp(filePath.extension().c_str(), L".exe") == 0);
    policyIn.requireSignature = requireSignature;

    const std::string normalizedExpected = toLowerAsciiLocal(trimAsciiLocal(expectedSha256Hex));
    if (!normalizedExpected.empty()) {
        policyIn.sha256Checked = true;
        std::string actualHex;
        policyIn.sha256Matched = computeFileSha256HexLocal(filePath, actualHex) && (actualHex == normalizedExpected);
    }

    policyIn.ed25519SigPresent = ed25519SigPresent;
    policyIn.ed25519SigValid = ed25519SigValid;
    policyIn.ed25519FailReason = std::string(ed25519FailReason);

    WinUtils::AuthenticodePolicyInspection authInsp{};
    if (policyIn.isExe && (requireSignature || ed25519SigPresent)) {
        authInsp = WinUtils::inspectAuthenticodeForUpdatePolicy(filePath, referenceHostPath);
        policyIn.hostTier = static_cast<HostAuthenticodeTier>(authInsp.hostTier);
        policyIn.targetAuthState = static_cast<TargetAuthenticodeState>(authInsp.targetState);
        policyIn.targetAuthReason = authInsp.reason;
    }

    const UpdateTrustDecision decision = evaluateUpdateTrustPolicy(policyIn);
    if (!decision.allowed) {
        outFailReason = decision.errorCode.empty() ? "signatureInvalid" : decision.errorCode;
        outDetail = decision.detail;
        outTerminalFailure = decision.terminalFailure;
        if (outFailReason == "signatureInvalid") {
            LOG_WARN(
                "UpdateChecker: trust policy rejected asset (asset={}, detail={}, terminal={}, ed25519Present={}, ed25519Valid={}, targetStatus=0x{:08X}, hostStatus=0x{:08X}, targetThumb={}, hostThumb={})",
                assetName,
                outDetail.empty() ? "unknown" : outDetail,
                outTerminalFailure,
                ed25519SigPresent,
                ed25519SigValid,
                static_cast<uint32_t>(authInsp.targetStatus),
                static_cast<uint32_t>(authInsp.hostStatus),
                authInsp.targetThumbPrefix.empty() ? "none" : authInsp.targetThumbPrefix,
                authInsp.hostThumbPrefix.empty() ? "none" : authInsp.hostThumbPrefix);
        }
        return false;
    }

    if (outTrustMode) {
        *outTrustMode = decision.trustMode;
    }
    return true;
}

bool UpdateChecker::verifyDownloadedAssetIntegrity(
    const std::filesystem::path& filePath,
    std::string_view assetName,
    std::string_view expectedSha256Hex,
    bool requireAuthenticodeForExe,
    std::string& outFailReason) {
    std::string detail;
    bool terminal = false;
    return verifyDownloadedAssetWithPolicy(
        filePath,
        assetName,
        expectedSha256Hex,
        requireAuthenticodeForExe,
        /*ed25519SigPresent=*/false,
        /*ed25519SigValid=*/false,
        /*ed25519FailReason=*/{},
        outFailReason,
        detail,
        terminal);
}

std::string UpdateChecker::extractExpectedSha256ForAsset(
    std::string_view sha256SumsBody,
    std::string_view assetName) {
    const std::string targetLow = toLowerAsciiLocal(assetName);
    if (targetLow.empty()) return {};

    size_t pos = 0;
    while (pos < sha256SumsBody.size()) {
        const size_t nl = sha256SumsBody.find('\n', pos);
        const std::string line = trimAsciiLocal(
            (nl == std::string_view::npos)
                ? sha256SumsBody.substr(pos)
                : sha256SumsBody.substr(pos, nl - pos));
        pos = (nl == std::string_view::npos) ? sha256SumsBody.size() : (nl + 1);
        if (line.size() < 66) continue;

        const size_t sp = line.find_first_of(" \t");
        if (sp != 64) continue;
        std::string hash = toLowerAsciiLocal(std::string_view(line).substr(0, 64));
        const bool validHex = std::all_of(hash.begin(), hash.end(), [](unsigned char c) {
            return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
        });
        if (!validHex) continue;

        std::string fileToken = trimAsciiLocal(std::string_view(line).substr(sp + 1));
        if (!fileToken.empty() && fileToken.front() == '*') {
            fileToken.erase(fileToken.begin());
        }
        const size_t slashPos = fileToken.find_last_of("/\\");
        if (slashPos != std::string::npos) {
            fileToken = fileToken.substr(slashPos + 1);
        }
        if (toLowerAsciiLocal(fileToken) == targetLow) {
            return hash;
        }
    }
    return {};
}

std::string UpdateChecker::formatReleaseNotesSummary(std::string_view rawNotes, size_t maxBytes) {
    if (rawNotes.empty()) return {};
    if (rawNotes.size() <= maxBytes) {
        return WinUtils::sanitizeUtf8(rawNotes);
    }
    return WinUtils::truncateUtf8Head(rawNotes, maxBytes) + "...";
}

}  // namespace tools3000::core
