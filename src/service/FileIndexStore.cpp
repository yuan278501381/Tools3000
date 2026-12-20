#include "FileIndexStore.h"
#include "PinyinEngine.h"

#include <algorithm>
#include <bit>
#include <cwctype>
#include <unordered_set>

namespace tools3000::service {

namespace {

// Multiplier from splitmix64. NTFS file reference numbers carry a sequence
// number in their high bits and a dense record index in their low bits, so the
// raw value clusters badly under a power-of-two mask and needs mixing.
constexpr uint64_t kMixConstant = 0x9E3779B97F4A7C15ULL;

inline wchar_t foldAsciiLower(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') {
        return static_cast<wchar_t>(ch - L'A' + L'a');
    }
    return ch;
}

inline bool eqAsciiLower(std::wstring_view s, std::wstring_view lowerLit) noexcept {
    if (s.size() != lowerLit.size()) return false;
    for (size_t i = 0; i < s.size(); ++i) {
        if (foldAsciiLower(s[i]) != lowerLit[i]) return false;
    }
    return true;
}

inline bool endsWithAsciiLower(std::wstring_view s, std::wstring_view lowerSuffix) noexcept {
    if (s.size() <= lowerSuffix.size()) return false;
    const size_t offset = s.size() - lowerSuffix.size();
    for (size_t i = 0; i < lowerSuffix.size(); ++i) {
        if (foldAsciiLower(s[offset + i]) != lowerSuffix[i]) return false;
    }
    return true;
}

inline bool containsUninstallKeyword(std::wstring_view name) noexcept {
    if (name.find(L"卸载") != std::wstring_view::npos) return true;
    constexpr std::wstring_view kUninst = L"uninstall";
    if (name.size() < kUninst.size()) return false;
    const size_t limit = name.size() - kUninst.size();
    for (size_t i = 0; i <= limit; ++i) {
        bool ok = true;
        for (size_t j = 0; j < kUninst.size(); ++j) {
            if (foldAsciiLower(name[i + j]) != kUninst[j]) {
                ok = false;
                break;
            }
        }
        if (ok) return true;
    }
    return false;
}

inline int32_t driveBasePriority(char driveLetter) noexcept {
    return (driveLetter != 'C' && driveLetter != 'c') ? 800 : 200;
}

void stepDirectoryState(
    std::wstring_view dirName,
    char driveLetter,
    uint8_t parentClassFlags,
    uint8_t parentStateBits,
    uint16_t parentDepth,
    uint8_t& outClassFlags,
    uint8_t& outStateBits,
    uint16_t& outDepth,
    int32_t& outFolderPriority,
    uint8_t& outPathTier
) noexcept {
    const int32_t basePrio = driveBasePriority(driveLetter);
    if (dirName.empty() || dirName == L".") {
        outClassFlags = parentClassFlags;
        outStateBits = parentStateBits;
        outDepth = parentDepth;
        outFolderPriority = basePrio;
        outPathTier = kPathTierPrimaryUser;
        return;
    }

    const uint16_t depth = (parentDepth < 60000u) ? static_cast<uint16_t>(parentDepth + 1u) : parentDepth;
    const bool parentWasWin = (parentStateBits & kDirStateParentWindows) != 0;
    const bool parentWasOffice = (parentStateBits & kDirStateParentOffice) != 0;

    uint8_t state = static_cast<uint8_t>(parentStateBits & ~(kDirStateParentWindows | kDirStateParentOffice));
    uint8_t cls = parentClassFlags;

    if (eqAsciiLower(dirName, L"windows")) {
        state |= kDirStateParentWindows;
    } else if (eqAsciiLower(dirName, L"office")) {
        state |= kDirStateParentOffice;
    }

    if (eqAsciiLower(dirName, L"$recycle.bin")) {
        cls |= (kDirClassRecycleBin | kDirClassContentSysPruned | kDirClassBottomPriority);
        cls = static_cast<uint8_t>(cls & ~kDirClassAppLauncherDir);
    } else if (eqAsciiLower(dirName, L"recent") && (parentWasWin || parentWasOffice)) {
        cls |= (kDirClassRecentDir | kDirClassBottomPriority);
        cls = static_cast<uint8_t>(cls & ~kDirClassAppLauncherDir);
    } else if ((eqAsciiLower(dirName, L"winsxs") || eqAsciiLower(dirName, L"system32")) && parentWasWin) {
        cls |= kDirClassContentSysPruned;
    }

    if (eqAsciiLower(dirName, L"users")) {
        state |= kDirStateSawUsers;
    } else if (eqAsciiLower(dirName, L"start menu")) {
        if ((cls & (kDirClassRecycleBin | kDirClassRecentDir | kDirClassBottomPriority)) == 0) {
            state |= kDirStateInStartMenu;
            cls |= kDirClassAppLauncherDir;
            cls = static_cast<uint8_t>(cls & ~kDirClassLowAppPriority);
        }
    } else if (eqAsciiLower(dirName, L"programs") && (state & kDirStateInStartMenu) != 0) {
        if ((cls & (kDirClassRecycleBin | kDirClassRecentDir | kDirClassBottomPriority)) == 0) {
            state |= kDirStateInPrograms;
            cls |= kDirClassAppLauncherDir;
        }
    }

    if (eqAsciiLower(dirName, L"npm-cache") || eqAsciiLower(dirName, L"pip") ||
        eqAsciiLower(dirName, L"go-build") || eqAsciiLower(dirName, L".gradle") ||
        eqAsciiLower(dirName, L"temp") || eqAsciiLower(dirName, L"tmp") ||
        eqAsciiLower(dirName, L"cache") || eqAsciiLower(dirName, L"caches") ||
        eqAsciiLower(dirName, L"inetcache") || eqAsciiLower(dirName, L"webcache") ||
        eqAsciiLower(dirName, L"gpucache") || eqAsciiLower(dirName, L"code cache") ||
        eqAsciiLower(dirName, L"shadercache") || eqAsciiLower(dirName, L"recent") ||
        eqAsciiLower(dirName, L"prefetch") || eqAsciiLower(dirName, L"winsxs") ||
        eqAsciiLower(dirName, L"$recycle.bin") || eqAsciiLower(dirName, L"node_modules") ||
        eqAsciiLower(dirName, L".git") || eqAsciiLower(dirName, L"cefcache") ||
        eqAsciiLower(dirName, L"crashpad") || eqAsciiLower(dirName, L"coverage_report") ||
        eqAsciiLower(dirName, L"__pycache__") || eqAsciiLower(dirName, L".vs")) {
        cls |= kDirClassBottomPriority;
        cls = static_cast<uint8_t>(cls & ~kDirClassAppLauncherDir);
    } else if ((cls & kDirClassBottomPriority) == 0) {
        if (eqAsciiLower(dirName, L"xwechat_files") || eqAsciiLower(dirName, L"xwechat") ||
            eqAsciiLower(dirName, L"wechat files") || eqAsciiLower(dirName, L"tencent files") ||
            eqAsciiLower(dirName, L"nt_qq") || eqAsciiLower(dirName, L"wxwork") ||
            eqAsciiLower(dirName, L"wecom") || eqAsciiLower(dirName, L"dingtalk") ||
            eqAsciiLower(dirName, L"feishu") || eqAsciiLower(dirName, L"lark") ||
            eqAsciiLower(dirName, L"telegram desktop") || eqAsciiLower(dirName, L"filestorage") ||
            eqAsciiLower(dirName, L"file_recv") || eqAsciiLower(dirName, L"filerecv") ||
            eqAsciiLower(dirName, L"msgattach")) {
            cls |= kDirClassChatHistory;
        } else if (eqAsciiLower(dirName, L"appdata") || eqAsciiLower(dirName, L"program files") ||
                   eqAsciiLower(dirName, L"programdata") || eqAsciiLower(dirName, L"program files (x86)") ||
                   eqAsciiLower(dirName, L"windows")) {
            if ((state & kDirStateInStartMenu) == 0) {
                cls |= kDirClassLowAppPriority;
            }
        } else if (eqAsciiLower(dirName, L"desktop")) {
            state |= kDirStateUserShellDir;
            if ((state & kDirStateSawUsers) != 0 &&
                (cls & (kDirClassBottomPriority | kDirClassChatHistory | kDirClassLowAppPriority)) == 0) {
                state |= kDirStateUserDesktop;
                cls |= kDirClassAppLauncherDir;
            }
        } else if (eqAsciiLower(dirName, L"documents") || eqAsciiLower(dirName, L"downloads")) {
            state |= kDirStateUserShellDir;
        } else if (eqAsciiLower(dirName, L"repo") || eqAsciiLower(dirName, L"repos") ||
                   eqAsciiLower(dirName, L"workspace") || eqAsciiLower(dirName, L"projects") ||
                   eqAsciiLower(dirName, L"code") || eqAsciiLower(dirName, L"src") ||
                   eqAsciiLower(dirName, L"source") || eqAsciiLower(dirName, L"dev") ||
                   eqAsciiLower(dirName, L"github")) {
            cls |= kDirClassDevWorkspace;
        }
    }

    int32_t prio = basePrio;
    uint8_t tier = kPathTierPrimaryUser;
    if ((cls & kDirClassBottomPriority) != 0) {
        prio = 1;
        tier = kPathTierTempNoise;
    } else if ((cls & kDirClassChatHistory) != 0) {
        prio = 80;
        tier = kPathTierChatHistory;
    } else if ((cls & kDirClassLowAppPriority) != 0) {
        prio = (std::min)(prio, 20);
        tier = kPathTierSystemAppData;
    } else {
        if ((state & kDirStateUserShellDir) != 0) {
            prio = (std::max)(prio, 2000);
        }
        if ((cls & kDirClassDevWorkspace) != 0) {
            prio = (std::max)(prio, 3500);
        }
        if (depth >= 1 && depth <= 3) {
            prio += static_cast<int32_t>((4 - depth) * 300);
        }
        tier = kPathTierPrimaryUser;
    }

    outClassFlags = cls;
    outStateBits = state;
    outDepth = depth;
    outFolderPriority = prio;
    outPathTier = tier;
}

}  // namespace

void computeLeafTierAndPriority(
    std::wstring_view leafName,
    bool isDirectory,
    uint64_t parentFrn,
    uint8_t parentDirClassFlags,
    uint8_t parentDirStateBits,
    int32_t parentFolderPriority,
    uint8_t& outPathTier,
    int32_t& outFolderPriority
) noexcept {
    if (!isDirectory && !leafName.empty()) {
        if (leafName.rfind(L"~$", 0) == 0 ||
            endsWithAsciiLower(leafName, L".tmp") ||
            endsWithAsciiLower(leafName, L".bak") ||
            endsWithAsciiLower(leafName, L".temp") ||
            endsWithAsciiLower(leafName, L".part") ||
            endsWithAsciiLower(leafName, L".crdownload")) {
            outPathTier = kPathTierTempNoise;
            outFolderPriority = 1;
            return;
        }

        const bool isAppShortcutExt =
            endsWithAsciiLower(leafName, L".lnk") ||
            endsWithAsciiLower(leafName, L".url") ||
            endsWithAsciiLower(leafName, L".appref-ms");
        const bool isDeskLink = endsWithAsciiLower(leafName, L".desklink");

        if (isAppShortcutExt || isDeskLink) {
            if ((parentDirClassFlags & (kDirClassBottomPriority | kDirClassRecentDir | kDirClassRecycleBin)) != 0) {
                outPathTier = kPathTierTempNoise;
                outFolderPriority = 1;
                return;
            }
            if (isAppShortcutExt && (parentDirClassFlags & kDirClassAppLauncherDir) != 0) {
                if (containsUninstallKeyword(leafName)) {
                    outPathTier = kPathTierSystemAppData;
                    outFolderPriority = 50;
                    return;
                }
                outPathTier = kPathTierAppLauncher;
                if ((parentDirStateBits & kDirStateInPrograms) != 0) {
                    outFolderPriority = 4800;
                } else if ((parentDirStateBits & kDirStateInStartMenu) != 0) {
                    outFolderPriority = 4600;
                } else {
                    outFolderPriority = 4500;
                }
                return;
            }
            outPathTier = kPathTierGenericShortcut;
            outFolderPriority = 10;
            return;
        }
    }

    if ((parentDirClassFlags & kDirClassBottomPriority) != 0) {
        outPathTier = kPathTierTempNoise;
        outFolderPriority = 1;
        return;
    }
    if ((parentDirClassFlags & kDirClassChatHistory) != 0) {
        outPathTier = kPathTierChatHistory;
        outFolderPriority = 80;
        return;
    }
    if ((parentDirClassFlags & kDirClassLowAppPriority) != 0) {
        outPathTier = kPathTierSystemAppData;
        outFolderPriority = 20;
        return;
    }

    outPathTier = kPathTierPrimaryUser;
    outFolderPriority = (parentFrn == 0) ? 200 : parentFolderPriority;
}

uint32_t FileIndexStore::fileTimeToUnixSec(uint64_t ft) noexcept {
    if (ft == 0) return 0;
    constexpr uint64_t kEpochDiff100ns = 116444736000000000ULL;
    constexpr uint64_t kTicksPerSec = 10000000ULL;
    if (ft <= kEpochDiff100ns) return 1u;
    const uint64_t sec = (ft - kEpochDiff100ns) / kTicksPerSec;
    if (sec == 0) return 1u;
    return static_cast<uint32_t>((std::min<uint64_t>)(sec, UINT32_MAX));
}

uint64_t FileIndexStore::unixSecToFileTime(uint32_t sec) noexcept {
    if (sec == 0) return 0;
    constexpr uint64_t kEpochDiff100ns = 116444736000000000ULL;
    constexpr uint64_t kTicksPerSec = 10000000ULL;
    return kEpochDiff100ns + static_cast<uint64_t>(sec) * kTicksPerSec;
}

bool FileIndexStore::isBaselineRecord(const StoredFileRecord& record) const noexcept {
    if (!m_baseline.records || m_baseline.recordCount == 0) {
        return false;
    }
    const uintptr_t addr = reinterpret_cast<uintptr_t>(&record);
    const uintptr_t begin = reinterpret_cast<uintptr_t>(m_baseline.records);
    const uintptr_t end = begin + static_cast<uintptr_t>(m_baseline.recordCount) * sizeof(StoredFileRecord);
    return addr >= begin && addr < end;
}

std::string_view FileIndexStore::baselineAsciiView(uint32_t offset, uint32_t length) const noexcept {
    if (length == 0 || !m_baseline.asciiPool) return {};
    const uint64_t off = static_cast<uint64_t>(offset);
    const uint64_t len = static_cast<uint64_t>(length);
    if (off > m_baseline.asciiPoolBytes || len > m_baseline.asciiPoolBytes - off) return {};
    return std::string_view(m_baseline.asciiPool + off, length);
}

std::wstring_view FileIndexStore::baselineWideView(uint32_t offset, uint32_t length) const noexcept {
    if (length == 0 || !m_baseline.widePool) return {};
    const uint64_t off = static_cast<uint64_t>(offset);
    const uint64_t len = static_cast<uint64_t>(length);
    if (off > m_baseline.widePoolChars || len > m_baseline.widePoolChars - off) return {};
    return std::wstring_view(m_baseline.widePool + off, length);
}

void FileIndexStore::rawNameView(const StoredFileRecord& record,
                                 std::string_view& outAscii,
                                 std::wstring_view& outWide) const noexcept {
    outAscii = {};
    outWide = {};
    const uint16_t len = record.nameLength();
    if (len == 0) return;
    if (isBaselineRecord(record)) {
        if (record.isAsciiName()) {
            outAscii = baselineAsciiView(record.nameOffset, len);
        } else {
            outWide = baselineWideView(record.nameOffset, len);
        }
    } else {
        if (record.isAsciiName()) {
            outAscii = m_arena.viewAscii(record.nameOffset, len);
        } else {
            outWide = m_arena.view(record.nameOffset, len);
        }
    }
}

bool FileIndexStore::rawPinyinView(const StoredFileRecord& record,
                                   std::string_view& outAscii,
                                   std::wstring_view& outWide,
                                   bool& outIsAscii) const noexcept {
    outAscii = {};
    outWide = {};
    outIsAscii = true;
    if (record.pinyinSlot == 0) return false;
    if (isBaselineRecord(record)) {
        if (!m_baseline.pinyin || record.pinyinSlot >= m_baseline.pinyinCount) return false;
        const auto& entry = m_baseline.pinyin[record.pinyinSlot];
        if (entry.initialsLength == 0) return false;
        outIsAscii = (entry.isAscii != 0);
        if (outIsAscii) {
            outAscii = baselineAsciiView(entry.initialsOffset, entry.initialsLength);
            return !outAscii.empty();
        }
        outWide = baselineWideView(entry.initialsOffset, entry.initialsLength);
        return !outWide.empty();
    }
    if (record.pinyinSlot >= m_pinyin.size()) return false;
    const auto& entry = m_pinyin[record.pinyinSlot];
    if (entry.initialsLength == 0) return false;
    outIsAscii = (entry.isAscii != 0);
    if (outIsAscii) {
        outAscii = m_arena.viewAscii(entry.initialsOffset, entry.initialsLength);
        return !outAscii.empty();
    }
    outWide = m_arena.view(entry.initialsOffset, entry.initialsLength);
    return !outWide.empty();
}

bool FileIndexStore::equalsRecordName(const StoredFileRecord& record, std::wstring_view rhs) const noexcept {
    const uint16_t len = record.nameLength();
    if (len != rhs.size()) return false;
    if (len == 0) return true;
    std::string_view av;
    std::wstring_view wv;
    rawNameView(record, av, wv);
    if (record.isAsciiName()) {
        if (av.size() != rhs.size()) return false;
        for (size_t i = 0; i < av.size(); ++i) {
            if (static_cast<uint16_t>(rhs[i]) != static_cast<unsigned char>(av[i])) {
                return false;
            }
        }
        return true;
    }
    return wv == rhs;
}

std::wstring_view FileIndexStore::viewRecordNameWidened(const StoredFileRecord& record,
                                                        std::wstring& scratch) const {
    const uint16_t len = record.nameLength();
    if (len == 0) return {};
    std::string_view av;
    std::wstring_view wv;
    rawNameView(record, av, wv);
    if (!record.isAsciiName()) {
        return wv;
    }
    scratch.resize(av.size());
    wchar_t* dst = scratch.data();
    const char* src = av.data();
    for (size_t i = 0; i < av.size(); ++i) {
        dst[i] = static_cast<wchar_t>(static_cast<unsigned char>(src[i]));
    }
    return std::wstring_view(dst, av.size());
}

void FileIndexStore::appendNameTo(const StoredFileRecord& record, std::wstring& dst) const {
    const uint16_t len = record.nameLength();
    if (len == 0) return;
    std::string_view av;
    std::wstring_view wv;
    rawNameView(record, av, wv);
    if (!record.isAsciiName()) {
        dst.append(wv.data(), wv.size());
        return;
    }
    const size_t prev = dst.size();
    dst.resize(prev + av.size());
    wchar_t* out = dst.data() + prev;
    const char* src = av.data();
    for (size_t i = 0; i < av.size(); ++i) {
        out[i] = static_cast<wchar_t>(static_cast<unsigned char>(src[i]));
    }
}

int FileIndexStore::compareNamesIgnoreCase(const StoredFileRecord& a, const StoredFileRecord& b) const noexcept {
    std::string_view avA, avB;
    std::wstring_view wvA, wvB;
    rawNameView(a, avA, wvA);
    rawNameView(b, avB, wvB);
    const bool asciiA = a.isAsciiName();
    const bool asciiB = b.isAsciiName();
    const size_t lenA = asciiA ? avA.size() : wvA.size();
    const size_t lenB = asciiB ? avB.size() : wvB.size();
    const size_t common = (lenA < lenB) ? lenA : lenB;

    if (asciiA && asciiB) {
        for (size_t i = 0; i < common; ++i) {
            unsigned char ca = static_cast<unsigned char>(avA[i]);
            unsigned char cb = static_cast<unsigned char>(avB[i]);
            if (ca >= 'A' && ca <= 'Z') ca = static_cast<unsigned char>(ca + 32);
            if (cb >= 'A' && cb <= 'Z') cb = static_cast<unsigned char>(cb + 32);
            if (ca != cb) return (ca < cb) ? -1 : 1;
        }
    } else if (!asciiA && !asciiB) {
        for (size_t i = 0; i < common; ++i) {
            const wchar_t ca = foldAsciiLower(wvA[i]);
            const wchar_t cb = foldAsciiLower(wvB[i]);
            if (ca != cb) return (ca < cb) ? -1 : 1;
        }
    } else {
        for (size_t i = 0; i < common; ++i) {
            const wchar_t ca = foldAsciiLower(
                asciiA ? static_cast<wchar_t>(static_cast<unsigned char>(avA[i])) : wvA[i]);
            const wchar_t cb = foldAsciiLower(
                asciiB ? static_cast<wchar_t>(static_cast<unsigned char>(avB[i])) : wvB[i]);
            if (ca != cb) return (ca < cb) ? -1 : 1;
        }
    }
    if (lenA != lenB) return (lenA < lenB) ? -1 : 1;
    return 0;
}

int FileIndexStore::compareNamesExact(const StoredFileRecord& a, const StoredFileRecord& b) const noexcept {
    std::string_view avA, avB;
    std::wstring_view wvA, wvB;
    rawNameView(a, avA, wvA);
    rawNameView(b, avB, wvB);
    const bool asciiA = a.isAsciiName();
    const bool asciiB = b.isAsciiName();
    const size_t lenA = asciiA ? avA.size() : wvA.size();
    const size_t lenB = asciiB ? avB.size() : wvB.size();
    const size_t common = (lenA < lenB) ? lenA : lenB;

    if (asciiA && asciiB) {
        for (size_t i = 0; i < common; ++i) {
            const unsigned char ca = static_cast<unsigned char>(avA[i]);
            const unsigned char cb = static_cast<unsigned char>(avB[i]);
            if (ca != cb) return (ca < cb) ? -1 : 1;
        }
    } else if (!asciiA && !asciiB) {
        for (size_t i = 0; i < common; ++i) {
            if (wvA[i] != wvB[i]) return (wvA[i] < wvB[i]) ? -1 : 1;
        }
    } else {
        for (size_t i = 0; i < common; ++i) {
            const wchar_t ca = asciiA ? static_cast<wchar_t>(static_cast<unsigned char>(avA[i])) : wvA[i];
            const wchar_t cb = asciiB ? static_cast<wchar_t>(static_cast<unsigned char>(avB[i])) : wvB[i];
            if (ca != cb) return (ca < cb) ? -1 : 1;
        }
    }
    if (lenA != lenB) return (lenA < lenB) ? -1 : 1;
    return 0;
}

uint64_t FileIndexStore::fileSizeOf(const StoredFileRecord& record) const noexcept {
    if (record.fileSize32 != StoredFileRecord::kLargeSizeSentinel) {
        return static_cast<uint64_t>(record.fileSize32);
    }
    if (isBaselineRecord(record)) {
        if (!m_baseline.largeSizes || m_baseline.largeSizeCount == 0) return 0ULL;
        const auto* begin = m_baseline.largeSizes;
        const auto* end = begin + m_baseline.largeSizeCount;
        const auto* it = std::lower_bound(
            begin, end, record.frn,
            [](const snapshot_v3::MappedLargeSizeEntry& entry, uint64_t targetFrn) noexcept {
                return entry.frn < targetFrn;
            });
        return (it != end && it->frn == record.frn) ? it->fileSize : 0ULL;
    }
    const auto it = m_largeSizes.find(record.frn);
    return (it != m_largeSizes.end()) ? it->second : 0ULL;
}

uint64_t FileIndexStore::creationTimeOf(const StoredFileRecord& record) const noexcept {
    if (!record.hasCreationTime()) return 0ULL;
    const auto it = m_creationTimes.find(record.frn);
    return (it != m_creationTimes.end()) ? unixSecToFileTime(it->second) : 0ULL;
}

void FileIndexStore::setFileSize(StoredFileRecord& record, uint64_t size) {
    if (size < StoredFileRecord::kLargeSizeSentinel) {
        if (record.fileSize32 == StoredFileRecord::kLargeSizeSentinel) {
            m_largeSizes.erase(record.frn);
        }
        record.fileSize32 = static_cast<uint32_t>(size);
    } else {
        record.fileSize32 = StoredFileRecord::kLargeSizeSentinel;
        m_largeSizes[record.frn] = size;
    }
}

void FileIndexStore::setCreationTime(StoredFileRecord& record, uint64_t creationTime) {
    if (creationTime == 0) {
        if (record.hasCreationTime()) {
            m_creationTimes.erase(record.frn);
            record.clearFlags(StoredFileRecord::FlagHasCreationTime);
        }
        return;
    }
    if (record.hasCreationTime() || m_creationTimes.size() < kMaxCreationTimeCacheEntries) {
        m_creationTimes[record.frn] = fileTimeToUnixSec(creationTime);
        record.addFlags(StoredFileRecord::FlagHasCreationTime);
    }
}

uint32_t FileIndexStore::internName(std::wstring_view nameView, bool& outIsAscii) {
    if (nameView.empty()) {
        outIsAscii = true;
        return 0;
    }
    outIsAscii = StringArena::isAsciiOnly(nameView);
    return outIsAscii
        ? m_arena.internAsciiFromWide(nameView)
        : m_arena.intern(nameView);
}

uint16_t FileIndexStore::estimateParentDepth(uint64_t parentFrn) const noexcept {
    uint16_t depth = 0;
    uint64_t cur = parentFrn;
    // Only depths 1..3 affect folderPriority bonus; capping walk at 8 is O(1) and cycle-safe.
    while (cur != 0 && depth < 8) {
        const StoredFileRecord* p = find(cur);
        if (!p || !p->isDirectory()) break;
        ++depth;
        if (p->parentFrn == 0 || p->parentFrn == cur) break;
        cur = p->parentFrn;
    }
    return depth;
}

uint64_t FileIndexStore::mixKey(uint64_t frn) noexcept {
    uint64_t x = frn * kMixConstant;
    x ^= x >> 29;
    x *= 0xBF58476D1CE4E5B9ULL;
    x ^= x >> 32;
    return x;
}

void FileIndexStore::reserve(size_t records) {
    m_records.reserve(records);
    m_pinyin.reserve((std::max<size_t>)(256, records / 12));
    m_arena.reserveInternTable((std::max<size_t>)(512, records / 2));
    rehash(minSlotsForLive(records));
}

void FileIndexStore::clear() {
    detachMappedBaseline();
    m_arena.clearToZero();
    m_records.clear();
    m_records.shrink_to_fit();
    m_pinyin.assign(1, PinyinEntry{});
    m_pinyin.shrink_to_fit();
    m_freePinyinSlots.clear();
    m_freePinyinSlots.shrink_to_fit();
    m_slots.clear();
    m_slots.shrink_to_fit();
    m_largeSizes.clear();
    m_creationTimes.clear();
    m_pinyinAsciiInitialsScratch.clear();
    m_pinyinAsciiInitialsScratch.shrink_to_fit();
    m_pinyinWideInitialsScratch.clear();
    m_pinyinWideInitialsScratch.shrink_to_fit();
    m_liveCount = 0;
    m_tombstones = 0;
    m_batchingSubtreeUpdates = false;
    m_pendingFullHierarchyRecompute = false;
    m_deferredSubtreeDirs.clear();
}

bool FileIndexStore::attachMappedBaseline(MappedVolumeBaseline baseline) {
    if (!baseline.valid()) {
        return false;
    }
    clear();
    m_baseline = std::move(baseline);
    if (m_baseline.driveLetter != 0) {
        m_driveLetter = m_baseline.driveLetter;
    }
    m_baseLiveCount = m_baseline.recordCount;
    return true;
}

void FileIndexStore::detachMappedBaseline() noexcept {
    m_baseline.reset();
    m_baseMaskedBits.clear();
    m_baseMaskedBits.shrink_to_fit();
    m_baseLiveCount = 0;
}

void FileIndexStore::maskBaselineIndex(uint32_t baseIdx) {
    if (baseIdx >= m_baseline.recordCount) return;
    const size_t wordCount = (static_cast<size_t>(m_baseline.recordCount) + 63u) >> 6;
    if (m_baseMaskedBits.size() < wordCount) {
        m_baseMaskedBits.resize(wordCount, 0ULL);
    }
    const size_t word = static_cast<size_t>(baseIdx) >> 6;
    const uint64_t bit = 1ULL << (baseIdx & 63u);
    if ((m_baseMaskedBits[word] & bit) == 0ULL) {
        m_baseMaskedBits[word] |= bit;
        if (m_baseLiveCount > 0) {
            --m_baseLiveCount;
        }
    }
}

uint32_t FileIndexStore::findBaselineIndex(uint64_t frn) const noexcept {
    if (!m_baseline.hashSlots || m_baseline.hashSlotCount == 0 || !m_baseline.records || frn == EmptyKey) {
        return kEmptySlot;
    }
    const uint32_t mask = m_baseline.hashSlotCount - 1u;
    uint32_t probe = static_cast<uint32_t>(mixKey(frn)) & mask;
    for (uint32_t steps = 0; steps < m_baseline.hashSlotCount; ++steps) {
        const uint32_t recIdx = m_baseline.hashSlots[probe];
        if (recIdx == kEmptySlot) {
            return kEmptySlot;
        }
        if (recIdx < m_baseline.recordCount) {
            const auto& rec = m_baseline.records[recIdx];
            if (rec.frn == frn) {
                return (!isBaseMasked(recIdx) && !rec.isDeleted()) ? recIdx : kEmptySlot;
            }
        }
        probe = (probe + 1u) & mask;
    }
    return kEmptySlot;
}

uint32_t FileIndexStore::promoteBaselineToDelta(uint32_t baseIdx) {
    const StoredFileRecord& src = m_baseline.records[baseIdx];
    StoredFileRecord copy = src;

    const uint16_t nameLen = copy.nameLength();
    if (nameLen > 0) {
        if (copy.isAsciiName()) {
            const auto av = baselineAsciiView(copy.nameOffset, nameLen);
            copy.nameOffset = m_arena.internAscii(av);
        } else {
            const auto wv = baselineWideView(copy.nameOffset, nameLen);
            copy.nameOffset = m_arena.intern(wv);
        }
    } else {
        copy.nameOffset = 0;
    }

    if (copy.pinyinSlot != 0 && m_baseline.pinyin && copy.pinyinSlot < m_baseline.pinyinCount) {
        const auto& srcPy = m_baseline.pinyin[copy.pinyinSlot];
        PinyinEntry deltaPy{};
        deltaPy.initialsLength = srcPy.initialsLength;
        deltaPy.isAscii = srcPy.isAscii;
        if (srcPy.initialsLength > 0) {
            if (srcPy.isAscii != 0) {
                deltaPy.initialsOffset =
                    m_arena.internAscii(baselineAsciiView(srcPy.initialsOffset, srcPy.initialsLength));
            } else {
                deltaPy.initialsOffset =
                    m_arena.intern(baselineWideView(srcPy.initialsOffset, srcPy.initialsLength));
            }
            copy.pinyinSlot = allocatePinyinSlot(deltaPy);
        } else {
            copy.pinyinSlot = 0;
        }
    } else {
        copy.pinyinSlot = 0;
    }

    if (copy.fileSize32 == StoredFileRecord::kLargeSizeSentinel) {
        const uint64_t bigSize = fileSizeOf(src);
        m_largeSizes[copy.frn] = bigSize;
    }
    copy.clearFlags(StoredFileRecord::FlagHasCreationTime);

    maskBaselineIndex(baseIdx);

    if (m_slots.empty()) {
        rehash(1024);
    }
    m_records.push_back(copy);
    const uint32_t deltaSlot = static_cast<uint32_t>(m_records.size() - 1);
    insertNewSlot(copy.frn, deltaSlot);
    ++m_liveCount;
    return deltaSlot;
}

size_t FileIndexStore::findProbeIndex(uint64_t frn) const noexcept {
    if (m_slots.empty() || frn == EmptyKey) return kNoSlotIndex;
    const size_t mask = m_slots.size() - 1;
    size_t probe = static_cast<size_t>(mixKey(frn)) & mask;
    for (size_t steps = 0; steps < m_slots.size(); ++steps) {
        const uint32_t recIdx = m_slots[probe];
        if (recIdx == kEmptySlot) {
            return kNoSlotIndex;
        }
        if (recIdx != kTombstoneSlot) {
            const auto& rec = m_records[recIdx];
            if (!rec.isDeleted() && rec.frn == frn) {
                return probe;
            }
        }
        probe = (probe + 1) & mask;
    }
    return kNoSlotIndex;
}

size_t FileIndexStore::probeForUpsert(uint64_t frn, size_t& outFirstTombstone) const noexcept {
    outFirstTombstone = kNoSlotIndex;
    const size_t mask = m_slots.size() - 1;
    size_t probe = static_cast<size_t>(mixKey(frn)) & mask;
    for (size_t steps = 0; steps < m_slots.size(); ++steps) {
        const uint32_t recIdx = m_slots[probe];
        if (recIdx == kEmptySlot) {
            return probe;
        }
        if (recIdx == kTombstoneSlot) {
            if (outFirstTombstone == kNoSlotIndex) {
                outFirstTombstone = probe;
            }
        } else {
            const auto& rec = m_records[recIdx];
            if (!rec.isDeleted() && rec.frn == frn) {
                return probe;
            }
        }
        probe = (probe + 1) & mask;
    }
    return outFirstTombstone != kNoSlotIndex ? outFirstTombstone : 0;
}

void FileIndexStore::rehash(size_t minimumSlots) {
    // Size strictly from live records + requested minimum so tombstone-triggered
    // rebuilds purge tombstones in place instead of doubling `m_slots` forever (`P-01`).
    const size_t liveFloor = minSlotsForLive(m_liveCount);
    const size_t targetMin = (std::max)(minimumSlots, liveFloor);
    size_t capacity = 1024;
    while (capacity < targetMin) capacity <<= 1;

    std::vector<uint32_t> newSlots(capacity, kEmptySlot);
    const size_t mask = capacity - 1;

    for (uint32_t recIdx : m_slots) {
        if (recIdx == kEmptySlot || recIdx == kTombstoneSlot) continue;
        if (recIdx >= m_records.size()) continue;
        const auto& rec = m_records[recIdx];
        if (rec.isDeleted() || rec.frn == EmptyKey) continue;
        size_t probe = static_cast<size_t>(mixKey(rec.frn)) & mask;
        while (newSlots[probe] != kEmptySlot) {
            probe = (probe + 1) & mask;
        }
        newSlots[probe] = recIdx;
    }

    m_slots = std::move(newSlots);
    m_tombstones = 0;
}

void FileIndexStore::insertNewSlot(uint64_t frn, uint32_t recordSlot) {
    // Linear probing degrades past ~70% occupied (live + tombstones) slots.
    if ((m_liveCount + m_tombstones + 1) * 10 >= m_slots.size() * 7) {
        const size_t desiredMin = ((m_liveCount + 1) * 10 >= m_slots.size() * 7)
            ? (m_slots.size() * 2)
            : m_slots.size();
        rehash(desiredMin);
    }

    size_t firstTombstone = kNoSlotIndex;
    const size_t probe = probeForUpsert(frn, firstTombstone);
    const size_t target = (firstTombstone != kNoSlotIndex) ? firstTombstone : probe;
    if (m_slots[target] == kTombstoneSlot && m_tombstones > 0) {
        --m_tombstones;
    }
    m_slots[target] = recordSlot;
}

uint32_t FileIndexStore::allocatePinyinSlot(const PinyinEntry& entry) {
    if (!m_freePinyinSlots.empty()) {
        const uint32_t slot = m_freePinyinSlots.back();
        m_freePinyinSlots.pop_back();
        m_pinyin[slot] = entry;
        return slot;
    }
    m_pinyin.push_back(entry);
    return static_cast<uint32_t>(m_pinyin.size() - 1);
}

void FileIndexStore::releasePinyinSlot(uint32_t& slot) noexcept {
    if (slot != 0 && slot < m_pinyin.size()) {
        m_pinyin[slot] = PinyinEntry{};
        m_freePinyinSlots.push_back(slot);
    }
    slot = 0;
}

void FileIndexStore::applyIncrementalTier(StoredFileRecord& record, std::wstring_view nameView) noexcept {
    const int32_t basePrio = driveBasePriority(m_driveLetter);
    uint8_t parentClass = 0;
    uint8_t parentState = 0;
    uint16_t parentDepth = 0;
    int32_t parentPrio = basePrio;

    if (record.parentFrn != 0 && record.parentFrn != record.frn) {
        const StoredFileRecord* parent = find(record.parentFrn);
        if (parent == nullptr || !parent->isTierComputed()) {
            record.clearFlags(StoredFileRecord::FlagTierComputed);
            record.setPathTier(kPathTierPrimaryUser);
            record.setFolderPriority(basePrio);
            return;
        }
        parentClass = parent->dirClassFlags;
        parentState = parent->dirStateBits;
        parentDepth = estimateParentDepth(record.parentFrn);
        parentPrio = parent->folderPriority();
    }

    int32_t outPrio = basePrio;
    uint8_t outTier = kPathTierPrimaryUser;
    if (record.isDirectory()) {
        uint16_t outDepth = 0;
        stepDirectoryState(
            nameView,
            m_driveLetter,
            parentClass,
            parentState,
            parentDepth,
            record.dirClassFlags,
            record.dirStateBits,
            outDepth,
            outPrio,
            outTier);
    } else {
        record.dirClassFlags = parentClass;
        record.dirStateBits = parentState;
        computeLeafTierAndPriority(
            nameView,
            false,
            record.parentFrn,
            parentClass,
            parentState,
            parentPrio,
            outTier,
            outPrio);
    }
    record.setFolderPriority(outPrio);
    record.setPathTier(outTier);
    record.addFlags(StoredFileRecord::FlagTierComputed);
}

void FileIndexStore::propagateAncestorsSizeChange(
    uint64_t startParentFrn,
    uint64_t oldSize,
    uint64_t newSize
) noexcept {
    if (oldSize == newSize || startParentFrn == 0) {
        return;
    }
    const bool isIncrease = (newSize > oldSize);
    const uint64_t delta = isIncrease ? (newSize - oldSize) : (oldSize - newSize);

    constexpr size_t kMaxChainDepth = 512;
    uint64_t visited[kMaxChainDepth];
    size_t visitedLen = 0;

    uint64_t curFrn = startParentFrn;
    while (curFrn != 0 && visitedLen < kMaxChainDepth) {
        bool cycle = false;
        for (size_t k = 0; k < visitedLen; ++k) {
            if (visited[k] == curFrn) {
                cycle = true;
                break;
            }
        }
        if (cycle) break;
        visited[visitedLen++] = curFrn;

        uint32_t deltaRecIdx = kEmptySlot;
        const size_t probe = findProbeIndex(curFrn);
        if (probe != kNoSlotIndex) {
            deltaRecIdx = m_slots[probe];
        } else if (isMappedBaselineActive()) {
            const uint32_t baseIdx = findBaselineIndex(curFrn);
            if (baseIdx == kEmptySlot) break;
            const auto& baseRec = m_baseline.records[baseIdx];
            if (baseRec.isDeleted() || !baseRec.isDirectory()) break;
            try {
                deltaRecIdx = promoteBaselineToDelta(baseIdx);
            } catch (...) {
                break;
            }
        } else {
            break;
        }

        auto& dirRec = m_records[deltaRecIdx];
        if (dirRec.isDeleted() || !dirRec.isDirectory()) break;

        const uint64_t curDirSize = fileSizeOf(dirRec);
        const uint64_t nextDirSize = isIncrease
            ? ((UINT64_MAX - curDirSize < delta) ? UINT64_MAX : (curDirSize + delta))
            : ((curDirSize > delta) ? (curDirSize - delta) : 0ULL);
        const uint64_t nextParentFrn = dirRec.parentFrn;
        const uint64_t selfFrn = dirRec.frn;
        try {
            setFileSize(dirRec, nextDirSize);
        } catch (...) {
            break;
        }

        if (nextParentFrn == 0 || nextParentFrn == selfFrn) break;
        curFrn = nextParentFrn;
    }
}

void FileIndexStore::beginBatchSubtreeUpdates() noexcept {
    m_batchingSubtreeUpdates = true;
}

void FileIndexStore::endBatchSubtreeUpdates() {
    if (!m_batchingSubtreeUpdates) return;
    m_batchingSubtreeUpdates = false;
    const bool needFull = m_pendingFullHierarchyRecompute;
    m_pendingFullHierarchyRecompute = false;
    std::unordered_set<uint64_t> deferred = std::move(m_deferredSubtreeDirs);
    m_deferredSubtreeDirs.clear();

    if (needFull) {
        recomputeHierarchyMetadata();
        return;
    }
    if (!deferred.empty()) {
        if (isMappedBaselineActive()) {
            recomputeSubtreesAfterDirectoryChanges(deferred);
        } else {
            recomputeHierarchyMetadata();
        }
    }
}

void FileIndexStore::scheduleSubtreeRecompute(uint64_t changedDirFrn) {
    if (changedDirFrn == EmptyKey) return;
    if (m_batchingSubtreeUpdates) {
        if (isMappedBaselineActive()) {
            m_deferredSubtreeDirs.insert(changedDirFrn);
        } else {
            m_pendingFullHierarchyRecompute = true;
        }
        return;
    }
    if (isMappedBaselineActive()) {
        std::unordered_set<uint64_t> single{changedDirFrn};
        recomputeSubtreesAfterDirectoryChanges(single);
    } else {
        recomputeHierarchyMetadata();
    }
}

void FileIndexStore::recomputeSubtreeAfterDirectoryChange(uint64_t changedDirFrn) {
    if (changedDirFrn == EmptyKey || !isMappedBaselineActive()) return;
    std::unordered_set<uint64_t> single{changedDirFrn};
    recomputeSubtreesAfterDirectoryChanges(single);
}

void FileIndexStore::recomputeSubtreesAfterDirectoryChanges(
    const std::unordered_set<uint64_t>& changedDirFrns
) {
    if (changedDirFrns.empty() || !isMappedBaselineActive()) return;

    constexpr size_t kMaxWalkDepth = 512;
    const size_t totalSlots = slotCount();
    std::vector<std::pair<uint16_t, uint64_t>> affectedDirs;
    std::vector<uint64_t> affectedFiles;

    // 仅对目录 FRN 记忆化其到最近脏祖先的距离：
    //   -1 表示该目录及其全部祖先均不在任何脏子树中；
    //    0 表示该目录本身即脏根；
    //   >0 表示该目录位于某个脏根下方第 dist 层。
    // 270 万普通文件只需查一次 parentFrn，彻底消灭 2,400 万次重复向上爬树。
    std::unordered_map<uint64_t, int16_t> dirDistMemo;
    dirDistMemo.reserve(65536);
    for (uint64_t rootFrn : changedDirFrns) {
        dirDistMemo.emplace(rootFrn, static_cast<int16_t>(0));
    }

    uint64_t chain[kMaxWalkDepth];
    auto resolveDirDist = [&](uint64_t startDirFrn) -> int16_t {
        if (startDirFrn == 0 || startDirFrn == EmptyKey) return -1;
        auto it0 = dirDistMemo.find(startDirFrn);
        if (it0 != dirDistMemo.end()) return it0->second;

        size_t chainLen = 0;
        uint64_t cur = startDirFrn;
        int16_t baseDist = -1;
        while (cur != 0 && cur != EmptyKey && chainLen < kMaxWalkDepth) {
            auto it = dirDistMemo.find(cur);
            if (it != dirDistMemo.end()) {
                baseDist = it->second;
                break;
            }
            chain[chainLen++] = cur;
            const StoredFileRecord* rec = find(cur);
            if (!rec || rec->parentFrn == 0 || rec->parentFrn == cur) {
                baseDist = -1;
                break;
            }
            cur = rec->parentFrn;
        }
        for (size_t idx = chainLen; idx > 0; --idx) {
            if (baseDist >= 0 && baseDist < static_cast<int16_t>(kMaxWalkDepth)) {
                ++baseDist;
            } else {
                baseDist = -1;
            }
            dirDistMemo.emplace(chain[idx - 1], baseDist);
        }
        return baseDist;
    };

    for (size_t i = 0; i < totalSlots; ++i) {
        const StoredFileRecord* rec = at(i);
        if (!rec || rec->parentFrn == 0) continue;
        if (changedDirFrns.find(rec->frn) != changedDirFrns.end()) continue;

        const int16_t parentDist = resolveDirDist(rec->parentFrn);
        if (parentDist < 0) continue;

        const uint16_t selfSteps = static_cast<uint16_t>(parentDist + 1);
        if (rec->isDirectory()) {
            dirDistMemo.emplace(rec->frn, static_cast<int16_t>(selfSteps));
            affectedDirs.emplace_back(selfSteps, rec->frn);
        } else {
            affectedFiles.push_back(rec->frn);
        }
    }

    if (affectedDirs.empty() && affectedFiles.empty()) return;

    std::sort(affectedDirs.begin(), affectedDirs.end(),
              [](const auto& a, const auto& b) noexcept { return a.first < b.first; });

    std::wstring nameScratch;
    auto recomputeNodeByFrn = [&](uint64_t frn) {
        uint32_t deltaSlot = kEmptySlot;
        const size_t probe = findProbeIndex(frn);
        if (probe != kNoSlotIndex) {
            deltaSlot = m_slots[probe];
        } else {
            const uint32_t baseIdx = findBaselineIndex(frn);
            if (baseIdx == kEmptySlot) return;
            deltaSlot = promoteBaselineToDelta(baseIdx);
        }
        auto& rec = m_records[deltaSlot];
        const std::wstring_view nv = viewRecordNameWidened(rec, nameScratch);
        applyIncrementalTier(rec, nv);
    };

    for (const auto& [depth, dirFrn] : affectedDirs) {
        (void)depth;
        recomputeNodeByFrn(dirFrn);
    }
    for (uint64_t fileFrn : affectedFiles) {
        recomputeNodeByFrn(fileFrn);
    }
}

void FileIndexStore::upsert(const FileRecordInit& init, bool metadataHydrated, bool bulkImport) {
    if (init.fileReferenceNumber == EmptyKey) return;
    if (m_slots.empty()) rehash(1024);

    const uint16_t nameLen = static_cast<uint16_t>(
        (std::min<size_t>)(init.fileName.size(), StoredFileRecord::kNameLenMask));
    const std::wstring_view nameView = std::wstring_view{init.fileName}.substr(0, nameLen);
    uint8_t newFlags = init.isDirectory ? StoredFileRecord::FlagDirectory : 0;
    if (metadataHydrated || init.fileSize > 0 || init.creationTime > 0) {
        newFlags |= StoredFileRecord::FlagMetadataHydrated;
    }

    size_t firstTombstone = kNoSlotIndex;
    const size_t existingProbe = probeForUpsert(init.fileReferenceNumber, firstTombstone);
    uint32_t existingRecSlot = m_slots[existingProbe];
    bool hasExistingLive =
        existingRecSlot != kEmptySlot &&
        existingRecSlot != kTombstoneSlot &&
        !m_records[existingRecSlot].isDeleted() &&
        m_records[existingRecSlot].frn == init.fileReferenceNumber;

    // 若记录存在于只读基线层，通过 Copy-On-Write 提升至 Delta，100% 复用既有更新逻辑
    if (!hasExistingLive && !bulkImport && isMappedBaselineActive()) {
        const uint32_t baseIdx = findBaselineIndex(init.fileReferenceNumber);
        if (baseIdx != kEmptySlot) {
            existingRecSlot = promoteBaselineToDelta(baseIdx);
            hasExistingLive = true;
        }
    }

    // Fast path for USN metadata updates where FRN and fileName are unchanged:
    // reuse existing StringArena offset and pinyinSlot without growing `m_pinyin`.
    if (hasExistingLive) {
        const auto& existingRead = m_records[existingRecSlot];
        if (existingRead.nameLength() == nameLen &&
            m_arena.equalsName(existingRead.nameOffset, existingRead.nameLength(), existingRead.isAsciiName(), nameView)) {
            const uint64_t oldParentFrn = existingRead.parentFrn;
            const uint64_t oldSize = fileSizeOf(existingRead);
            const bool parentChanged = (oldParentFrn != init.parentFileReferenceNumber);
            const bool dirFlagChanged = (existingRead.isDirectory() != init.isDirectory);
            const uint8_t preservedHydrated =
                static_cast<uint8_t>(existingRead.flags() & StoredFileRecord::FlagMetadataHydrated);
            const uint8_t preservedAscii =
                static_cast<uint8_t>(existingRead.flags() & StoredFileRecord::FlagAsciiName);
            const uint8_t preservedCreation =
                static_cast<uint8_t>(existingRead.flags() & StoredFileRecord::FlagHasCreationTime);
            const uint8_t preservedTier =
                (!parentChanged && !dirFlagChanged)
                    ? static_cast<uint8_t>(existingRead.flags() & StoredFileRecord::FlagTierComputed)
                    : 0u;

            auto& existing = m_records[existingRecSlot];
            existing.parentFrn = init.parentFileReferenceNumber;
            const uint64_t nextSize = (init.isDirectory && !dirFlagChanged && init.fileSize == 0)
                ? oldSize
                : init.fileSize;
            setFileSize(existing, nextSize);
            existing.lastWriteSec = fileTimeToUnixSec(init.lastWriteTime);
            existing.attributes16 = StoredFileRecord::packAttributes16(init.fileAttributes);
            existing.setFlags(static_cast<uint8_t>(
                newFlags | preservedHydrated | preservedAscii | preservedCreation | preservedTier));
            setCreationTime(existing, init.creationTime);
            const uint64_t newParentFrn = existing.parentFrn;

            if (!init.isDirectory && !dirFlagChanged) {
                if (parentChanged) {
                    propagateAncestorsSizeChange(oldParentFrn, oldSize, 0);
                    propagateAncestorsSizeChange(newParentFrn, 0, nextSize);
                } else if (oldSize != nextSize) {
                    propagateAncestorsSizeChange(newParentFrn, oldSize, nextSize);
                }
            }

            // 注意：propagateAncestorsSizeChange 可能触发基线祖先 CoW 提升并扩容 m_records，
            // 此处必须按 existingRecSlot 下标重新取引用。
            auto& refreshed = m_records[existingRecSlot];
            if (parentChanged || dirFlagChanged || !refreshed.isTierComputed()) {
                const uint8_t oldDirClass = refreshed.dirClassFlags;
                const uint8_t oldDirState = refreshed.dirStateBits;
                const int32_t oldFolderPrio = refreshed.folderPriority();
                const uint8_t oldPathTier = refreshed.pathTier();
                const bool oldTierComputed = refreshed.isTierComputed();
                applyIncrementalTier(refreshed, nameView);
                const bool subtreeStateChanged =
                    dirFlagChanged ||
                    parentChanged ||
                    oldDirClass != refreshed.dirClassFlags ||
                    oldDirState != refreshed.dirStateBits ||
                    oldFolderPrio != refreshed.folderPriority() ||
                    oldPathTier != refreshed.pathTier() ||
                    oldTierComputed != refreshed.isTierComputed();
                if (subtreeStateChanged && (refreshed.isDirectory() || dirFlagChanged)) {
                    scheduleSubtreeRecompute(init.fileReferenceNumber);
                }
            }
            return;
        }
    }

    // Check CJK presence for side-table pinyin indexing.
    bool hasChinese = false;
    for (wchar_t ch : nameView) {
        const auto code = static_cast<uint16_t>(ch);
        if ((code >= 0x4E00 && code <= 0x9FFF) || (code >= 0x3400 && code <= 0x4DBF)) {
            hasChinese = true;
            break;
        }
    }

    PinyinEntry newPinyin{};
    if (hasChinese) {
        PinyinEngine::BuildNormalizedInitials(
            nameView,
            m_pinyinAsciiInitialsScratch,
            m_pinyinWideInitialsScratch
        );
        newPinyin.initialsLength = static_cast<uint16_t>(
            (std::min<size_t>)(m_pinyinWideInitialsScratch.size(), 0xFFFF));
        const std::wstring_view pyView =
            std::wstring_view{m_pinyinWideInitialsScratch}.substr(0, newPinyin.initialsLength);
        if (StringArena::isAsciiOnly(pyView)) {
            newPinyin.isAscii = 1;
            newPinyin.initialsOffset = m_arena.internAsciiFromWide(pyView);
        } else {
            newPinyin.isAscii = 0;
            newPinyin.initialsOffset = m_arena.intern(pyView);
        }
    }

    bool nameIsAscii = true;
    const uint32_t internedNameOffset = internName(nameView, nameIsAscii);
    if (nameIsAscii) {
        newFlags |= StoredFileRecord::FlagAsciiName;
    }

    if (hasExistingLive) {
        auto& existing = m_records[existingRecSlot];
        const bool wasDirectory = existing.isDirectory();
        const uint64_t oldParentFrn = existing.parentFrn;
        const uint64_t oldSize = fileSizeOf(existing);
        const bool parentChanged = (oldParentFrn != init.parentFileReferenceNumber);
        const bool dirFlagChanged = (wasDirectory != init.isDirectory);
        const uint8_t preservedHydrated =
            static_cast<uint8_t>(existing.flags() & StoredFileRecord::FlagMetadataHydrated);
        const uint8_t preservedCreation =
            static_cast<uint8_t>(existing.flags() & StoredFileRecord::FlagHasCreationTime);

        // `P-01`: Reuse existing `pinyinSlot` in-place on CJK -> CJK rename;
        // recycle old `pinyinSlot` into free-list on CJK -> ASCII rename!
        uint32_t updatedPinyinSlot = existing.pinyinSlot;
        if (hasChinese) {
            if (updatedPinyinSlot != 0 && updatedPinyinSlot < m_pinyin.size()) {
                m_pinyin[updatedPinyinSlot] = newPinyin;
            } else {
                updatedPinyinSlot = allocatePinyinSlot(newPinyin);
            }
        } else if (updatedPinyinSlot != 0) {
            releasePinyinSlot(updatedPinyinSlot);
        }

        existing.parentFrn = init.parentFileReferenceNumber;
        const uint64_t nextSize = (init.isDirectory && !dirFlagChanged && init.fileSize == 0)
            ? oldSize
            : init.fileSize;
        setFileSize(existing, nextSize);
        existing.lastWriteSec = fileTimeToUnixSec(init.lastWriteTime);
        existing.attributes16 = StoredFileRecord::packAttributes16(init.fileAttributes);
        existing.setNameLength(nameLen);
        existing.nameOffset = internedNameOffset;
        existing.pinyinSlot = updatedPinyinSlot;
        existing.setFlags(static_cast<uint8_t>(newFlags | preservedHydrated | preservedCreation));
        setCreationTime(existing, init.creationTime);
        const uint64_t newParentFrn = existing.parentFrn;

        if (!init.isDirectory && !dirFlagChanged) {
            if (parentChanged) {
                propagateAncestorsSizeChange(oldParentFrn, oldSize, 0);
                propagateAncestorsSizeChange(newParentFrn, 0, nextSize);
            } else if (oldSize != nextSize) {
                propagateAncestorsSizeChange(newParentFrn, oldSize, nextSize);
            }
        }

        auto& refreshed = m_records[existingRecSlot];
        const uint8_t oldDirClass = refreshed.dirClassFlags;
        const uint8_t oldDirState = refreshed.dirStateBits;
        const int32_t oldFolderPrio = refreshed.folderPriority();
        const uint8_t oldPathTier = refreshed.pathTier();
        const bool oldTierComputed = refreshed.isTierComputed();
        applyIncrementalTier(refreshed, nameView);
        const bool subtreeStateChanged =
            dirFlagChanged ||
            parentChanged ||
            oldDirClass != refreshed.dirClassFlags ||
            oldDirState != refreshed.dirStateBits ||
            oldFolderPrio != refreshed.folderPriority() ||
            oldPathTier != refreshed.pathTier() ||
            oldTierComputed != refreshed.isTierComputed();
        if (subtreeStateChanged && (wasDirectory || refreshed.isDirectory())) {
            scheduleSubtreeRecompute(init.fileReferenceNumber);
        }
        return;
    }

    StoredFileRecord record{};
    record.frn = init.fileReferenceNumber;
    record.parentFrn = init.parentFileReferenceNumber;
    record.lastWriteSec = fileTimeToUnixSec(init.lastWriteTime);
    record.attributes16 = StoredFileRecord::packAttributes16(init.fileAttributes);
    record.setNameLength(nameLen);
    record.setFlags(newFlags);
    record.nameOffset = internedNameOffset;
    setFileSize(record, init.fileSize);
    setCreationTime(record, init.creationTime);
    if (hasChinese) {
        record.pinyinSlot = allocatePinyinSlot(newPinyin);
    }
    if (!bulkImport) {
        applyIncrementalTier(record, nameView);
    }

    m_records.push_back(record);
    insertNewSlot(init.fileReferenceNumber, static_cast<uint32_t>(m_records.size() - 1));
    ++m_liveCount;

    if (!bulkImport && !record.isDirectory() && init.fileSize > 0) {
        propagateAncestorsSizeChange(record.parentFrn, 0, init.fileSize);
    }
}

bool FileIndexStore::updateMetadata(uint64_t frn, uint64_t fileSize,
                                    uint64_t creationTime, uint64_t lastWriteTime) noexcept {
    uint32_t deltaSlot = kEmptySlot;
    const size_t probe = findProbeIndex(frn);
    if (probe != kNoSlotIndex) {
        deltaSlot = m_slots[probe];
    } else if (isMappedBaselineActive()) {
        const uint32_t baseIdx = findBaselineIndex(frn);
        if (baseIdx == kEmptySlot) return false;
        const auto& baseRec = m_baseline.records[baseIdx];
        if (baseRec.isDeleted()) return false;
        const uint32_t newLastWriteSec = (lastWriteTime != 0) ? fileTimeToUnixSec(lastWriteTime) : baseRec.lastWriteSec;
        const uint64_t baseSize = fileSizeOf(baseRec);
        // 若基线记录已水合且所有元数据分毫不差，跳过无意义的 Copy-On-Write 零堆分配
        if (baseRec.isMetadataHydrated() &&
            (baseRec.isDirectory() || baseSize == fileSize) &&
            creationTime == 0 &&
            newLastWriteSec == baseRec.lastWriteSec) {
            return true;
        }
        try {
            deltaSlot = promoteBaselineToDelta(baseIdx);
        } catch (...) {
            return false;
        }
    } else {
        return false;
    }

    if (m_records[deltaSlot].isDeleted()) return false;

    const bool isDir = m_records[deltaSlot].isDirectory();
    const uint64_t parentFrn = m_records[deltaSlot].parentFrn;
    if (!isDir) {
        const uint64_t oldSize = fileSizeOf(m_records[deltaSlot]);
        if (oldSize != fileSize) {
            try {
                setFileSize(m_records[deltaSlot], fileSize);
            } catch (...) {
                return false;
            }
            propagateAncestorsSizeChange(parentFrn, oldSize, fileSize);
        }
    }
    auto& refreshed = m_records[deltaSlot];
    if (creationTime != 0) {
        try {
            setCreationTime(refreshed, creationTime);
        } catch (...) {
            return false;
        }
    }
    if (lastWriteTime != 0) refreshed.lastWriteSec = fileTimeToUnixSec(lastWriteTime);
    refreshed.addFlags(StoredFileRecord::FlagMetadataHydrated);
    return true;
}

bool FileIndexStore::markMetadataDirty(uint64_t frn) noexcept {
    const size_t probe = findProbeIndex(frn);
    if (probe != kNoSlotIndex) {
        auto& record = m_records[m_slots[probe]];
        if (record.isDeleted() || record.isDirectory()) return false;
        record.clearFlags(StoredFileRecord::FlagMetadataHydrated);
        return true;
    }
    if (isMappedBaselineActive()) {
        const uint32_t baseIdx = findBaselineIndex(frn);
        if (baseIdx == kEmptySlot) return false;
        const auto& baseRec = m_baseline.records[baseIdx];
        if (baseRec.isDeleted() || baseRec.isDirectory()) return false;
        if (!baseRec.isMetadataHydrated()) {
            return true;
        }
        try {
            const uint32_t deltaSlot = promoteBaselineToDelta(baseIdx);
            m_records[deltaSlot].clearFlags(StoredFileRecord::FlagMetadataHydrated);
            return true;
        } catch (...) {
            return false;
        }
    }
    return false;
}

bool FileIndexStore::erase(uint64_t frn) {
    if (m_batchingSubtreeUpdates) {
        m_deferredSubtreeDirs.erase(frn);
    }
    const size_t probe = findProbeIndex(frn);
    if (probe != kNoSlotIndex) {
        auto& record = m_records[m_slots[probe]];
        if (record.isDeleted()) return false;

        const uint64_t oldSize = fileSizeOf(record);
        const uint64_t parentFrn = record.parentFrn;
        if (record.fileSize32 == StoredFileRecord::kLargeSizeSentinel) {
            m_largeSizes.erase(record.frn);
            record.fileSize32 = 0;
        }
        if (record.hasCreationTime()) {
            m_creationTimes.erase(record.frn);
            record.clearFlags(StoredFileRecord::FlagHasCreationTime);
        }
        if (record.pinyinSlot != 0) {
            releasePinyinSlot(record.pinyinSlot);
        }
        record.addFlags(StoredFileRecord::FlagDeleted);
        m_slots[probe] = kTombstoneSlot;
        --m_liveCount;
        ++m_tombstones;

        if (oldSize > 0) {
            propagateAncestorsSizeChange(parentFrn, oldSize, 0);
        }
        return true;
    }

    if (isMappedBaselineActive()) {
        const uint32_t baseIdx = findBaselineIndex(frn);
        if (baseIdx == kEmptySlot) return false;
        const auto& baseRec = m_baseline.records[baseIdx];
        const uint64_t oldSize = fileSizeOf(baseRec);
        const uint64_t parentFrn = baseRec.parentFrn;
        maskBaselineIndex(baseIdx);
        if (oldSize > 0) {
            propagateAncestorsSizeChange(parentFrn, oldSize, 0);
        }
        return true;
    }

    return false;
}

const StoredFileRecord* FileIndexStore::find(uint64_t frn) const noexcept {
    const size_t probe = findProbeIndex(frn);
    if (probe != kNoSlotIndex) {
        const auto& record = m_records[m_slots[probe]];
        return record.isDeleted() ? nullptr : &record;
    }
    if (isMappedBaselineActive()) {
        const uint32_t baseIdx = findBaselineIndex(frn);
        if (baseIdx != kEmptySlot) {
            return &m_baseline.records[baseIdx];
        }
    }
    return nullptr;
}

uint32_t FileIndexStore::findSlotIndex(uint64_t frn) const noexcept {
    const size_t probe = findProbeIndex(frn);
    if (probe != kNoSlotIndex) {
        const uint32_t recIdx = m_slots[probe];
        return m_records[recIdx].isDeleted()
            ? kEmptySlot
            : (m_baseline.recordCount + recIdx);
    }
    if (isMappedBaselineActive()) {
        return findBaselineIndex(frn);
    }
    return kEmptySlot;
}

void FileIndexStore::recomputeHierarchyMetadata() {
    if (isMappedBaselineActive()) {
        // 只读基线层在落盘前已完成全量层级计算，严禁写只读页；此处仅补算 Delta 中尚未计算的记录。
        std::wstring scratch;
        for (auto& rec : m_records) {
            if (!rec.isDeleted() && !rec.isTierComputed()) {
                applyIncrementalTier(rec, viewRecordNameWidened(rec, scratch));
            }
        }
        return;
    }
    if (m_records.empty()) return;

    const int32_t basePrio = driveBasePriority(m_driveLetter);
    for (auto& rec : m_records) {
        if (!rec.isDeleted()) {
            rec.clearFlags(StoredFileRecord::FlagTierComputed);
            if (rec.isDirectory()) {
                setFileSize(rec, 0);
            }
        }
    }

    // Transient per-slot depth table (freed immediately on return; 0 bytes resident RAM).
    std::vector<uint16_t> treeDepths(m_records.size(), 0);
    FileViewScratch scratch;

    constexpr size_t kMaxChainDepth = 512;
    uint32_t chain[kMaxChainDepth];

    // Pass 1: Memoized top-down evaluation of all live directory records.
    for (size_t i = 0; i < m_records.size(); ++i) {
        auto& startRec = m_records[i];
        if (startRec.isDeleted() || !startRec.isDirectory() || startRec.isTierComputed()) {
            continue;
        }

        size_t chainLen = 0;
        uint32_t curIdx = static_cast<uint32_t>(i);
        uint8_t curClass = 0;
        uint8_t curState = 0;
        uint16_t curDepth = 0;

        while (chainLen < kMaxChainDepth) {
            auto& curRec = m_records[curIdx];
            if (curRec.isTierComputed()) {
                curClass = curRec.dirClassFlags;
                curState = curRec.dirStateBits;
                curDepth = treeDepths[curIdx];
                break;
            }
            chain[chainLen++] = curIdx;
            if (curRec.parentFrn == 0 || curRec.parentFrn == curRec.frn) {
                break;
            }
            const size_t parentProbe = findProbeIndex(curRec.parentFrn);
            if (parentProbe == kNoSlotIndex) {
                break;
            }
            const uint32_t parentIdx = m_slots[parentProbe];
            bool cycle = false;
            for (size_t k = 0; k < chainLen; ++k) {
                if (chain[k] == parentIdx) {
                    cycle = true;
                    break;
                }
            }
            if (cycle) break;
            curIdx = parentIdx;
        }

        for (size_t step = chainLen; step > 0; --step) {
            const uint32_t dirIdx = chain[step - 1];
            auto& dirRec = m_records[dirIdx];
            const std::wstring_view dirName = m_arena.viewWidened(
                dirRec.nameOffset, dirRec.nameLength(), dirRec.isAsciiName(), scratch.nameBuf);
            int32_t dirPrio = basePrio;
            uint8_t dirTier = kPathTierPrimaryUser;
            uint16_t outDepth = 0;
            stepDirectoryState(
                dirName,
                m_driveLetter,
                curClass,
                curState,
                curDepth,
                dirRec.dirClassFlags,
                dirRec.dirStateBits,
                outDepth,
                dirPrio,
                dirTier);
            treeDepths[dirIdx] = outDepth;
            dirRec.setFolderPriority(dirPrio);
            dirRec.setPathTier(dirTier);
            dirRec.addFlags(StoredFileRecord::FlagTierComputed);

            curClass = dirRec.dirClassFlags;
            curState = dirRec.dirStateBits;
            curDepth = outDepth;
        }
    }

    // Pass 2: O(1) evaluation of all live file records + direct-parent size accumulation.
    uint64_t cachedParentFrn = UINT64_MAX;
    uint32_t cachedParentSlot = kEmptySlot;
    uint8_t cachedParentClass = 0;
    uint8_t cachedParentState = 0;
    int32_t cachedParentPrio = basePrio;

    for (auto& rec : m_records) {
        if (rec.isDeleted() || rec.isDirectory()) continue;
        const std::wstring_view leafName = m_arena.viewWidened(
            rec.nameOffset, rec.nameLength(), rec.isAsciiName(), scratch.nameBuf);
        if (rec.parentFrn == 0 || rec.parentFrn == rec.frn) {
            rec.dirClassFlags = 0;
            rec.dirStateBits = 0;
            uint8_t leafTier = kPathTierPrimaryUser;
            int32_t leafPrio = basePrio;
            computeLeafTierAndPriority(
                leafName,
                false,
                0,
                0,
                0,
                basePrio,
                leafTier,
                leafPrio);
            rec.setPathTier(leafTier);
            rec.setFolderPriority(leafPrio);
            rec.addFlags(StoredFileRecord::FlagTierComputed);
            continue;
        }

        if (rec.parentFrn != cachedParentFrn) {
            cachedParentFrn = rec.parentFrn;
            const size_t parentProbe = findProbeIndex(rec.parentFrn);
            if (parentProbe != kNoSlotIndex) {
                const uint32_t pIdx = m_slots[parentProbe];
                const auto& parent = m_records[pIdx];
                if (!parent.isDeleted() && parent.isDirectory()) {
                    cachedParentSlot = pIdx;
                    cachedParentClass = parent.dirClassFlags;
                    cachedParentState = parent.dirStateBits;
                    cachedParentPrio = parent.folderPriority();
                } else {
                    cachedParentSlot = kEmptySlot;
                    cachedParentClass = 0;
                    cachedParentState = 0;
                    cachedParentPrio = basePrio;
                }
            } else {
                cachedParentSlot = kEmptySlot;
                cachedParentClass = 0;
                cachedParentState = 0;
                cachedParentPrio = basePrio;
            }
        }

        rec.dirClassFlags = cachedParentClass;
        rec.dirStateBits = cachedParentState;
        uint8_t leafTier = kPathTierPrimaryUser;
        int32_t leafPrio = basePrio;
        computeLeafTierAndPriority(
            leafName,
            false,
            rec.parentFrn,
            cachedParentClass,
            cachedParentState,
            cachedParentPrio,
            leafTier,
            leafPrio);
        rec.setPathTier(leafTier);
        rec.setFolderPriority(leafPrio);
        rec.addFlags(StoredFileRecord::FlagTierComputed);

        const uint64_t recSize = fileSizeOf(rec);
        if (recSize > 0 && cachedParentSlot != kEmptySlot) {
            auto& directParent = m_records[cachedParentSlot];
            const uint64_t parentSize = fileSizeOf(directParent);
            const uint64_t nextParentSize = (UINT64_MAX - parentSize < recSize)
                ? UINT64_MAX
                : (parentSize + recSize);
            setFileSize(directParent, nextParentSize);
        }
    }

    // Pass 3: Single bottom-up pass over directories (ordered deepest -> shallowest) so directory
    // size roll-up runs in O(numDirectories) instead of O(numFiles * treeDepth) random hash walks.
    uint16_t maxDirDepth = 0;
    size_t dirCount = 0;
    for (size_t i = 0; i < m_records.size(); ++i) {
        const auto& rec = m_records[i];
        if (!rec.isDeleted() && rec.isDirectory()) {
            ++dirCount;
            if (treeDepths[i] > maxDirDepth) maxDirDepth = treeDepths[i];
        }
    }
    if (dirCount > 0) {
        const size_t bucketCount = static_cast<size_t>((std::min<uint16_t>)(maxDirDepth, kMaxChainDepth)) + 1;
        std::vector<size_t> counts(bucketCount, 0);
        for (size_t i = 0; i < m_records.size(); ++i) {
            const auto& rec = m_records[i];
            if (!rec.isDeleted() && rec.isDirectory()) {
                const size_t d = (std::min<size_t>)(treeDepths[i], bucketCount - 1);
                ++counts[d];
            }
        }
        std::vector<size_t> offsets(bucketCount + 1, 0);
        for (size_t d = 0; d < bucketCount; ++d) {
            offsets[d + 1] = offsets[d] + counts[d];
        }
        std::vector<uint32_t> dirsByDepth(dirCount);
        std::vector<size_t> writePos = offsets;
        for (size_t i = 0; i < m_records.size(); ++i) {
            const auto& rec = m_records[i];
            if (!rec.isDeleted() && rec.isDirectory()) {
                const size_t d = (std::min<size_t>)(treeDepths[i], bucketCount - 1);
                dirsByDepth[writePos[d]++] = static_cast<uint32_t>(i);
            }
        }
        for (size_t d = bucketCount; d > 0; --d) {
            for (size_t pos = offsets[d - 1]; pos < offsets[d]; ++pos) {
                const uint32_t childIdx = dirsByDepth[pos];
                const auto& childDir = m_records[childIdx];
                const uint64_t childSize = fileSizeOf(childDir);
                if (childSize == 0 || childDir.parentFrn == 0 || childDir.parentFrn == childDir.frn) {
                    continue;
                }
                const size_t pProbe = findProbeIndex(childDir.parentFrn);
                if (pProbe == kNoSlotIndex) continue;
                const uint32_t parentIdx = m_slots[pProbe];
                auto& parentDir = m_records[parentIdx];
                if (parentDir.isDeleted() || !parentDir.isDirectory() || treeDepths[parentIdx] >= treeDepths[childIdx]) {
                    continue;
                }
                const uint64_t parentSize = fileSizeOf(parentDir);
                const uint64_t nextParentSize = (UINT64_MAX - parentSize < childSize)
                    ? UINT64_MAX
                    : (parentSize + childSize);
                setFileSize(parentDir, nextParentSize);
            }
        }
    }
}

FileRecord FileIndexStore::view(const StoredFileRecord& record, FileViewScratch& scratch) const {
    FileRecord out;
    out.fileReferenceNumber = record.frn;
    out.parentFileReferenceNumber = record.parentFrn;
    out.fileName = viewRecordNameWidened(record, scratch.nameBuf);
    out.normalizedName = out.fileName;
    out.isDirectory = record.isDirectory();
    out.fileAttributes = record.unpackAttributes();
    out.fileSize = fileSizeOf(record);
    out.creationTime = creationTimeOf(record);
    out.lastWriteTime = lastWriteTimeOf(record);

    std::string_view pyAscii;
    std::wstring_view pyWide;
    bool pyIsAscii = true;
    if (!rawPinyinView(record, pyAscii, pyWide, pyIsAscii)) {
        out.pinyinInitials = out.fileName;
        out.pinyinFull = out.fileName;
    } else if (pyIsAscii) {
        scratch.pinyinBuf.resize(pyAscii.size());
        wchar_t* dst = scratch.pinyinBuf.data();
        const char* src = pyAscii.data();
        for (size_t i = 0; i < pyAscii.size(); ++i) {
            dst[i] = static_cast<wchar_t>(static_cast<unsigned char>(src[i]));
        }
        out.pinyinInitials = std::wstring_view(dst, pyAscii.size());
        out.pinyinFull = {};
    } else {
        out.pinyinInitials = pyWide;
        out.pinyinFull = {};
    }
    return out;
}

FileRecord FileIndexStore::view(const StoredFileRecord& record) const {
    thread_local FileViewScratch tlsScratch;
    return view(record, tlsScratch);
}

void FileIndexStore::forEach(const std::function<void(const StoredFileRecord&)>& visit) const {
    if (isMappedBaselineActive()) {
        for (uint32_t i = 0; i < m_baseline.recordCount; ++i) {
            if (isBaseMasked(i)) continue;
            const auto& rec = m_baseline.records[i];
            if (!rec.isDeleted()) visit(rec);
        }
    }
    for (const auto& record : m_records) {
        if (!record.isDeleted()) visit(record);
    }
}

size_t FileIndexStore::deletedBaselineCount() const noexcept {
    if (!isMappedBaselineActive() || m_baseMaskedBits.empty()) return 0u;
    size_t count = 0u;
    const size_t baseCount = static_cast<size_t>(m_baseline.recordCount);
    for (size_t wordIdx = 0; wordIdx < m_baseMaskedBits.size(); ++wordIdx) {
        uint64_t bits = m_baseMaskedBits[wordIdx];
        while (bits != 0ULL) {
            const unsigned tz = static_cast<unsigned>(std::countr_zero(bits));
            bits &= (bits - 1ULL);
            const size_t baseIdx = (wordIdx << 6) + tz;
            if (baseIdx >= baseCount) break;
            const auto& baseRec = m_baseline.records[baseIdx];
            if (baseRec.isDeleted() || baseRec.frn == 0) continue;
            if (findProbeIndex(baseRec.frn) == kNoSlotIndex) {
                ++count;
            }
        }
    }
    return count;
}

void FileIndexStore::forEachDeltaChange(
    const std::function<void(const StoredFileRecord&)>& onLiveDeltaRecord,
    const std::function<void(uint64_t)>& onDeletedBaselineFrn) const {
    if (onLiveDeltaRecord) {
        for (const auto& record : m_records) {
            if (!record.isDeleted()) {
                onLiveDeltaRecord(record);
            }
        }
    }
    if (onDeletedBaselineFrn && isMappedBaselineActive() && !m_baseMaskedBits.empty()) {
        const size_t baseCount = static_cast<size_t>(m_baseline.recordCount);
        for (size_t wordIdx = 0; wordIdx < m_baseMaskedBits.size(); ++wordIdx) {
            uint64_t bits = m_baseMaskedBits[wordIdx];
            while (bits != 0ULL) {
                const unsigned tz = static_cast<unsigned>(std::countr_zero(bits));
                bits &= (bits - 1ULL);
                const size_t baseIdx = (wordIdx << 6) + tz;
                if (baseIdx >= baseCount) break;
                const auto& baseRec = m_baseline.records[baseIdx];
                if (baseRec.isDeleted() || baseRec.frn == 0) continue;
                if (findProbeIndex(baseRec.frn) == kNoSlotIndex) {
                    onDeletedBaselineFrn(baseRec.frn);
                }
            }
        }
    }
}

void FileIndexStore::compactIfSparse() {
    const size_t deadRecords = (m_records.size() > m_liveCount) ? (m_records.size() - m_liveCount) : 0;
    if (deadRecords == 0 || deadRecords * 4 < m_records.size()) return;

    std::vector<StoredFileRecord> live;
    live.reserve(m_liveCount);
    for (const auto& record : m_records) {
        if (!record.isDeleted()) live.push_back(record);
    }
    m_records = std::move(live);
    m_tombstones = 0;

    if (m_records.empty()) {
        m_largeSizes.clear();
        m_creationTimes.clear();
    }

    size_t capacity = 1024;
    const size_t minSlots = minSlotsForLive(m_records.size());
    while (capacity < minSlots) capacity <<= 1;
    m_slots.assign(capacity, kEmptySlot);
    const size_t mask = capacity - 1;
    for (size_t i = 0; i < m_records.size(); ++i) {
        size_t probe = static_cast<size_t>(mixKey(m_records[i].frn)) & mask;
        while (m_slots[probe] != kEmptySlot) {
            probe = (probe + 1) & mask;
        }
        m_slots[probe] = static_cast<uint32_t>(i);
    }
}

void FileIndexStore::shrinkExcessCapacity() {
    compactIfSparse();
    releaseBuildScratch();

    m_records.shrink_to_fit();
    m_pinyin.shrink_to_fit();
    m_freePinyinSlots.shrink_to_fit();

    if (m_liveCount == 0) {
        m_arena.clearToZero();
        m_records.clear();
        m_records.shrink_to_fit();
        m_pinyin.assign(1, PinyinEntry{});
        m_pinyin.shrink_to_fit();
        m_freePinyinSlots.clear();
        m_freePinyinSlots.shrink_to_fit();
        m_slots.clear();
        m_slots.shrink_to_fit();
        m_largeSizes.clear();
        m_creationTimes.clear();
        m_tombstones = 0;
        return;
    }

    size_t targetCap = 1024;
    const size_t minSlots = minSlotsForLive(m_liveCount);
    while (targetCap < minSlots) {
        targetCap <<= 1;
    }

    if (m_slots.size() > targetCap * 2) {
        std::vector<uint32_t> newSlots(targetCap, kEmptySlot);
        const size_t mask = targetCap - 1;
        for (size_t i = 0; i < m_records.size(); ++i) {
            const auto& rec = m_records[i];
            if (rec.isDeleted() || rec.frn == EmptyKey) continue;
            size_t probe = static_cast<size_t>(mixKey(rec.frn)) & mask;
            while (newSlots[probe] != kEmptySlot) {
                probe = (probe + 1) & mask;
            }
            newSlots[probe] = static_cast<uint32_t>(i);
        }
        m_slots = std::move(newSlots);
        m_slots.shrink_to_fit();
        m_tombstones = 0;
    } else if (m_slots.capacity() > m_slots.size()) {
        m_slots.shrink_to_fit();
    }
}

uint64_t FileIndexStore::privateHeapBytes() const noexcept {
    return m_arena.approximateBytes() +
           static_cast<uint64_t>(m_records.capacity()) * sizeof(StoredFileRecord) +
           static_cast<uint64_t>(m_pinyin.capacity()) * sizeof(PinyinEntry) +
           static_cast<uint64_t>(m_freePinyinSlots.capacity()) * sizeof(uint32_t) +
           static_cast<uint64_t>(m_slots.capacity()) * sizeof(uint32_t) +
           static_cast<uint64_t>(m_baseMaskedBits.capacity()) * sizeof(uint64_t) +
           static_cast<uint64_t>(m_largeSizes.size()) * 48ULL +
           static_cast<uint64_t>(m_creationTimes.size()) * 40ULL;
}

uint64_t FileIndexStore::approximateBytes() const noexcept {
    return privateHeapBytes() + m_baseline.mappedBytes;
}

}  // namespace tools3000::service
