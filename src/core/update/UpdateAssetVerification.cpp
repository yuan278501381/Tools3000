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
#include "core/update/Ed25519Verifier.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <wincrypt.h>
#include <winhttp.h>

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
constexpr size_t kMaxSmallTextBytes = 1024u * 1024u;
constexpr int kManifestFetchTimeoutMs = 3500;

struct ParsedHttpsUrlLocal {
    std::wstring host;
    std::wstring path;
    INTERNET_PORT port = INTERNET_DEFAULT_HTTPS_PORT;
    bool valid = false;
};

ParsedHttpsUrlLocal crackHttpsUrlLocal(std::string_view urlUtf8) {
    ParsedHttpsUrlLocal out{};
    const std::wstring wUrl = WinUtils::utf8ToWstring(std::string(urlUtf8));
    URL_COMPONENTSW uc{};
    uc.dwStructSize = sizeof(uc);
    wchar_t hostBuf[256] = {};
    wchar_t pathBuf[2048] = {};
    uc.lpszHostName = hostBuf;
    uc.dwHostNameLength = static_cast<DWORD>(std::size(hostBuf));
    uc.lpszUrlPath = pathBuf;
    uc.dwUrlPathLength = static_cast<DWORD>(std::size(pathBuf));
    if (!WinHttpCrackUrl(wUrl.c_str(), static_cast<DWORD>(wUrl.size()), 0, &uc)) {
        return out;
    }
    if (uc.nScheme != INTERNET_SCHEME_HTTPS || uc.dwHostNameLength == 0) {
        return out;
    }
    out.host.assign(uc.lpszHostName, uc.dwHostNameLength);
    out.path.assign(uc.lpszUrlPath, uc.dwUrlPathLength);
    if (out.path.empty()) out.path = L"/";
    out.port = uc.nPort ? uc.nPort : INTERNET_DEFAULT_HTTPS_PORT;
    out.valid = true;
    return out;
}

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
    const std::filesystem::path& referenceHostPath,
    bool ed25519SigFetchTransientFailure,
    bool* outPreserveDownloadedAsset) {
    outFailReason.clear();
    outDetail.clear();
    outTerminalFailure = false;
    if (outTrustMode) outTrustMode->clear();
    if (outPreserveDownloadedAsset) *outPreserveDownloadedAsset = false;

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
    policyIn.ed25519SigFetchTransientFailure = ed25519SigFetchTransientFailure;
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
        if (outPreserveDownloadedAsset) {
            *outPreserveDownloadedAsset = decision.preserveDownloadedAsset;
        }
        if (outFailReason == "signatureInvalid" || outFailReason == "signatureFetchFailed") {
            LOG_WARN(
                "UpdateChecker: trust policy rejected asset (asset={}, reason={}, detail={}, terminal={}, preservePart={}, ed25519Present={}, ed25519Valid={}, sigTransient={}, targetStatus=0x{:08X}, hostStatus=0x{:08X}, targetThumb={}, hostThumb={})",
                assetName,
                outFailReason,
                outDetail.empty() ? "unknown" : outDetail,
                outTerminalFailure,
                decision.preserveDownloadedAsset,
                ed25519SigPresent,
                ed25519SigValid,
                ed25519SigFetchTransientFailure,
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

bool UpdateChecker::isOfficialGitHubDownloadUrl(std::string_view url) noexcept {
    try {
        const std::string low = toLowerAsciiLocal(trimAsciiLocal(url));
        if (low.rfind("https://", 0) != 0) return false;
        if (low.rfind("https://github.com/yuan278501381/tools3000/", 0) == 0) {
            return true;
        }
        const size_t hostStart = 8;
        const size_t slash = low.find('/', hostStart);
        const std::string_view host = (slash == std::string::npos)
            ? std::string_view(low).substr(hostStart)
            : std::string_view(low).substr(hostStart, slash - hostStart);
        return host == "objects.githubusercontent.com" ||
               host == "release-assets.githubusercontent.com" ||
               host == "github-releases.githubusercontent.com";
    } catch (...) {
        return false;
    }
}

bool UpdateChecker::fetchSmallHttpsText(
    std::string_view url,
    std::stop_token stopToken,
    std::mutex& reqMutex,
    void*& activeReqSlot,
    std::string& outBody,
    DWORD* outHttpStatus,
    int timeoutMs) {
    if (outHttpStatus) *outHttpStatus = 0;
    if (!isTrustedReleaseDownloadUrl(url)) return false;
    const ParsedHttpsUrlLocal parsed = crackHttpsUrlLocal(url);
    if (!parsed.valid) return false;

    const int effectiveTimeoutMs = (timeoutMs > 0) ? timeoutMs : kManifestFetchTimeoutMs;
    HINTERNET session = WinHttpOpen(
        L"Tools3000/1.0 (Update Checker)", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) return false;
    WinHttpSetTimeouts(session, effectiveTimeoutMs, effectiveTimeoutMs, effectiveTimeoutMs, effectiveTimeoutMs);
    DWORD redirectPolicy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    WinHttpSetOption(session, WINHTTP_OPTION_REDIRECT_POLICY, &redirectPolicy, sizeof(redirectPolicy));

    HINTERNET connection = WinHttpConnect(session, parsed.host.c_str(), parsed.port, 0);
    HINTERNET request = nullptr;
    bool registered = false;
    bool ok = false;
    if (connection && !stopToken.stop_requested()) {
        request = WinHttpOpenRequest(
            connection, L"GET", parsed.path.c_str(), nullptr, WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    }
    if (request) {
        {
            std::lock_guard lock(reqMutex);
            if (!stopToken.stop_requested()) {
                activeReqSlot = request;
                registered = true;
            }
        }
        if (!stopToken.stop_requested() &&
            WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                WINHTTP_HEADER_NAME_BY_INDEX, &statusCode, &statusSize, WINHTTP_NO_HEADER_INDEX);
            if (outHttpStatus) *outHttpStatus = statusCode;
            if (statusCode == 200) {
                outBody.clear();
                bool readOk = true;
                while (!stopToken.stop_requested()) {
                    DWORD avail = 0;
                    if (!WinHttpQueryDataAvailable(request, &avail)) { readOk = false; break; }
                    if (avail == 0) break;
                    if (outBody.size() + avail > kMaxSmallTextBytes) { readOk = false; break; }
                    const size_t off = outBody.size();
                    outBody.resize(off + avail);
                    DWORD got = 0;
                    if (!WinHttpReadData(request, outBody.data() + off, avail, &got)) { readOk = false; break; }
                    outBody.resize(off + got);
                    if (got == 0) break;
                }
                ok = readOk && !stopToken.stop_requested();
            }
        }
    }
    bool closedExternally = false;
    {
        std::lock_guard lock(reqMutex);
        if (registered) {
            if (activeReqSlot == request) activeReqSlot = nullptr;
            else closedExternally = true;
        }
    }
    if (request && !closedExternally) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    return ok;
}

void UpdateChecker::ensureAuthoritativeReleaseManifest(
    AuthoritativeManifestState& state,
    std::string_view officialChecksumUrl,
    std::string_view targetVersion,
    std::string_view assetName,
    bool mirrorEnabled,
    bool preferMirrorFirst,
    std::stop_token stopToken,
    std::mutex& reqMutex,
    void*& activeReqSlot) {
    if (!needsManifestOrSignatureFetch(state) || stopToken.stop_requested()) {
        return;
    }

    state.ed25519SigFetchTransientFailure = false;

    auto evaluateSigForBody = [&](const std::string& sums, const std::string& sig) -> bool {
        if (trimAsciiLocal(sig).empty()) return false;
        state.ed25519SigPresent = true;
        state.ed25519SigNotFound = false;
        state.ed25519SigFetchTransientFailure = false;
        state.ed25519SigValid = verifyOfficialReleaseManifest(
            sums, sig, state.ed25519KeyId, state.ed25519FailReason);
        if (state.ed25519SigValid) {
            LOG_INFO("UpdateChecker: Ed25519 release manifest signature verified (keyId={}, asset={})",
                     state.ed25519KeyId, assetName);
        } else {
            LOG_WARN("UpdateChecker: Ed25519 release manifest signature rejected (asset={}, reason={})",
                     assetName, state.ed25519FailReason);
        }
        return state.ed25519SigValid;
    };

    auto fetchSigForAuthoritativeSums = [&]() {
        if (state.sumsBody.empty() || state.ed25519SigPresent || state.ed25519SigNotFound ||
            stopToken.stop_requested()) {
            return;
        }
        bool anyAttempted = false;
        bool allConfirmedNotFound = true;
        bool sawTransientError = false;

        auto trySigUrl = [&](std::string_view sigUrl, bool requireMirrorTrust) -> bool {
            if (sigUrl.empty() || stopToken.stop_requested()) return false;
            const bool urlTrusted = requireMirrorTrust
                ? isTrustedMirrorDownloadUrl(sigUrl)
                : isOfficialGitHubDownloadUrl(sigUrl);
            if (!urlTrusted) return false;
            anyAttempted = true;
            std::string sigBody;
            DWORD httpStatus = 0;
            const bool fetched = fetchSmallHttpsText(
                sigUrl, stopToken, reqMutex, activeReqSlot, sigBody, &httpStatus, kManifestFetchTimeoutMs);
            const auto st = classifyManifestHttpFetch(fetched, httpStatus);
            if (st == ManifestFetchStatus::Ok && !trimAsciiLocal(sigBody).empty()) {
                state.sigBody = std::move(sigBody);
                (void)evaluateSigForBody(state.sumsBody, state.sigBody);
                return true;
            }
            if (st == ManifestFetchStatus::NotFound) {
                return false;
            }
            allConfirmedNotFound = false;
            sawTransientError = true;
            return false;
        };

        const std::string mirrorSigUrl = (mirrorEnabled && !targetVersion.empty())
            ? buildCandidateMirrorDownloadUrl(targetVersion, "SHA256SUMS.txt.sig")
            : std::string{};
        const std::string officialSigUrl =
            (!officialChecksumUrl.empty() && isOfficialGitHubDownloadUrl(officialChecksumUrl))
                ? (std::string(officialChecksumUrl) + ".sig")
                : std::string{};

        if (preferMirrorFirst) {
            if (trySigUrl(mirrorSigUrl, /*requireMirrorTrust=*/true)) return;
            if (trySigUrl(officialSigUrl, /*requireMirrorTrust=*/false)) return;
        } else {
            if (trySigUrl(officialSigUrl, /*requireMirrorTrust=*/false)) return;
            if (trySigUrl(mirrorSigUrl, /*requireMirrorTrust=*/true)) return;
        }

        if (!state.ed25519SigPresent && anyAttempted) {
            if (allConfirmedNotFound && !sawTransientError) {
                state.ed25519SigNotFound = true;
            } else if (sawTransientError) {
                state.ed25519SigFetchTransientFailure = true;
            }
        }
    };

    auto tryMirrorSignedManifest = [&]() -> bool {
        if (!mirrorEnabled || targetVersion.empty() || stopToken.stop_requested()) return false;
        const std::string mirrorSumsUrl = buildCandidateMirrorDownloadUrl(targetVersion, "SHA256SUMS.txt");
        const std::string mirrorSigUrl = buildCandidateMirrorDownloadUrl(targetVersion, "SHA256SUMS.txt.sig");
        if (!isTrustedMirrorDownloadUrl(mirrorSumsUrl) || !isTrustedMirrorDownloadUrl(mirrorSigUrl)) {
            return false;
        }
        std::string sumsBody;
        std::string sigBody;
        DWORD sumsStatus = 0;
        DWORD sigStatus = 0;
        if (!fetchSmallHttpsText(mirrorSumsUrl, stopToken, reqMutex, activeReqSlot, sumsBody, &sumsStatus, kManifestFetchTimeoutMs)) {
            return false;
        }
        const bool sigFetched = fetchSmallHttpsText(
            mirrorSigUrl, stopToken, reqMutex, activeReqSlot, sigBody, &sigStatus, kManifestFetchTimeoutMs);
        const auto sigSt = classifyManifestHttpFetch(sigFetched, sigStatus);
        if (sigSt == ManifestFetchStatus::Ok) {
            const std::string extracted = extractExpectedSha256ForAsset(sumsBody, assetName);
            if (!extracted.empty() && evaluateSigForBody(sumsBody, sigBody)) {
                state.sumsBody = std::move(sumsBody);
                state.sigBody = std::move(sigBody);
                state.expectedSha256 = extracted;
                return true;
            }
        } else if (sigSt == ManifestFetchStatus::TransientError) {
            state.ed25519SigFetchTransientFailure = true;
        }
        return false;
    };

    auto tryOfficialManifest = [&]() -> bool {
        if (officialChecksumUrl.empty() || !isOfficialGitHubDownloadUrl(officialChecksumUrl) ||
            stopToken.stop_requested()) {
            return false;
        }
        std::string sumsBody;
        DWORD sumsStatus = 0;
        if (fetchSmallHttpsText(officialChecksumUrl, stopToken, reqMutex, activeReqSlot, sumsBody, &sumsStatus, kManifestFetchTimeoutMs)) {
            const std::string extracted = extractExpectedSha256ForAsset(sumsBody, assetName);
            if (!extracted.empty()) {
                state.sumsBody = std::move(sumsBody);
                state.expectedSha256 = extracted;
                fetchSigForAuthoritativeSums();
                return true;
            }
        }
        return false;
    };

    // 0. 已拿到官方 SHA256SUMS.txt 时，直接补拉 .sig（绝不因过早置位跳过 #420）
    if (!state.expectedSha256.empty() && !state.sumsBody.empty()) {
        fetchSigForAuthoritativeSums();
        return;
    }

    // 1. 当镜像已测速更快或官方易超时时，优先用 R2 + 硬编码官方 Ed25519 公钥 300ms 零信任秒验，彻底消除 16~24s 头阻塞
    if (preferMirrorFirst && tryMirrorSignedManifest()) {
        return;
    }
    if (tryOfficialManifest()) {
        return;
    }
    if (!preferMirrorFirst) {
        (void)tryMirrorSignedManifest();
    }
}

}  // namespace tools3000::core
