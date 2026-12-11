/**
 * Tools3000 - High Performance Windows Productivity Suite
 *
 * Copyright (c) 2026 Yy1 (GitHub yuan278501381) <https://github.com/yuan278501381> & Tools3000 contributors
 *
 * Licensed under the GPL-3.0 License.
 */
#include "dialog/SystemRecentFolders.h"

#include <objbase.h>
#include <shlobj.h>

#include <algorithm>
#include <array>
#include <cstring>
#include <cwchar>
#include <cwctype>
#include <unordered_set>
#include <utility>

namespace tools3000::dialog {

namespace {

constexpr wchar_t kLastVisitedKey[] =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ComDlg32\\LastVisitedPidlMRU";
constexpr wchar_t kOpenSaveAllTypesKey[] =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ComDlg32\\OpenSavePidlMRU\\*";
constexpr wchar_t kExplorerPoliciesKey[] =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer";
constexpr wchar_t kExplorerAdvancedKey[] =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

constexpr size_t kShellLinkHeaderSize = 0x4C;
constexpr uint32_t kHasLinkTargetIdList = 0x00000001;
// MS-SHLLINK LinkCLSID {00021401-0000-0000-C000-000000000046}（小端序存储）
constexpr std::array<uint8_t, 16> kShellLinkClsid = {
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46};
constexpr size_t kMaxMruIndices = 1024;
constexpr size_t kMaxExeNameChars = 520;
// 最近项目目录可能积累上千个快捷方式：只解析最新的若干个，菜单弹出保持毫秒级
constexpr size_t kRecentShortcutScanFactor = 4;
constexpr size_t kMaxRecentShortcutsEnumerated = 8192;

uint16_t readU16(const uint8_t* p) noexcept {
    return static_cast<uint16_t>(p[0] | (static_cast<uint16_t>(p[1]) << 8));
}

uint32_t readU32(const uint8_t* p) noexcept {
    return static_cast<uint32_t>(p[0]) |
           (static_cast<uint32_t>(p[1]) << 8) |
           (static_cast<uint32_t>(p[2]) << 16) |
           (static_cast<uint32_t>(p[3]) << 24);
}

std::string toUtf8(std::wstring_view w) {
    if (w.empty()) return {};
    const int n = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()),
                                      nullptr, 0, nullptr, nullptr);
    if (n <= 0) return {};
    std::string out(static_cast<size_t>(n), '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), n, nullptr, nullptr);
    return out;
}

std::wstring toWide(std::string_view s) {
    if (s.empty()) return {};
    const int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring out(static_cast<size_t>(n), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n);
    return out;
}

std::string_view baseName(std::string_view path) noexcept {
    const size_t slash = path.find_last_of("\\/");
    return slash == std::string_view::npos ? path : path.substr(slash + 1);
}

bool isSeparator(wchar_t ch) noexcept {
    return ch == L'\\' || ch == L'/';
}

/// key 位于 baseKey 目录之下（或相同）
bool isSameOrUnderFolderKey(const std::string& key, const std::string& baseKey) {
    if (baseKey.empty() || key.size() < baseKey.size()) return false;
    if (key.compare(0, baseKey.size(), baseKey) != 0) return false;
    return key.size() == baseKey.size() || baseKey.back() == '\\' || key[baseKey.size()] == '\\';
}

class ScopedRegKey {
public:
    ScopedRegKey() = default;
    ScopedRegKey(const ScopedRegKey&) = delete;
    ScopedRegKey& operator=(const ScopedRegKey&) = delete;
    ~ScopedRegKey() {
        if (m_key) RegCloseKey(m_key);
    }
    bool open(HKEY root, const wchar_t* subKey) {
        return RegOpenKeyExW(root, subKey, 0, KEY_READ, &m_key) == ERROR_SUCCESS;
    }
    HKEY get() const noexcept { return m_key; }

private:
    HKEY m_key{nullptr};
};

bool readBinaryValue(HKEY key, const wchar_t* name, std::vector<uint8_t>& out) {
    DWORD type = 0;
    DWORD size = 0;
    if (RegQueryValueExW(key, name, nullptr, &type, nullptr, &size) != ERROR_SUCCESS) return false;
    if (type != REG_BINARY || size == 0 || size > SystemRecentFolders::kMaxRegistryValueBytes) return false;
    out.resize(size);
    if (RegQueryValueExW(key, name, nullptr, &type, out.data(), &size) != ERROR_SUCCESS || type != REG_BINARY) {
        return false;
    }
    out.resize(size);
    return true;
}

bool readDword(HKEY root, const wchar_t* subKey, const wchar_t* name, DWORD& out) {
    DWORD size = sizeof(DWORD);
    return RegGetValueW(root, subKey, name, RRF_RT_REG_DWORD, nullptr, &out, &size) == ERROR_SUCCESS;
}

bool readSmallFile(const std::wstring& path, std::vector<uint8_t>& out) {
    HANDLE file = CreateFileW(path.c_str(), GENERIC_READ,
                              FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                              nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (file == INVALID_HANDLE_VALUE) return false;
    bool ok = false;
    LARGE_INTEGER size{};
    if (GetFileSizeEx(file, &size) && size.QuadPart > 0 &&
        size.QuadPart <= static_cast<LONGLONG>(SystemRecentFolders::kMaxShortcutBytes)) {
        out.resize(static_cast<size_t>(size.QuadPart));
        DWORD read = 0;
        ok = ReadFile(file, out.data(), static_cast<DWORD>(out.size()), &read, nullptr) != FALSE &&
             read == out.size();
    }
    CloseHandle(file);
    return ok;
}

std::string longTempFolderKey() {
    wchar_t raw[MAX_PATH + 1] = {};
    const DWORD n = GetTempPathW(MAX_PATH + 1, raw);
    if (n == 0 || n > MAX_PATH) return {};
    // GitHub 托管机等环境的 TEMP 为 8.3 短路径（RUNNER~1），PIDL 解析出的是长路径：统一后再比较
    std::wstring longPath(32768, L'\0');
    const DWORD m = GetLongPathNameW(raw, longPath.data(), static_cast<DWORD>(longPath.size()));
    if (m == 0 || m >= longPath.size()) {
        longPath = raw;
    } else {
        longPath.resize(m);
    }
    return SystemRecentFolders::folderKey(toUtf8(longPath));
}

enum class LocalDirectoryState : uint8_t { Directory, NotDirectory, Unknown };

/// 仅对本地固定盘 / 内存盘做属性查询；网络、光驱、可移动盘一律 Unknown，绝不触发 I/O 挂起
LocalDirectoryState localDirectoryState(const std::string& utf8Path) {
    std::wstring w = toWide(utf8Path);
    if (w.size() < 3 || w[1] != L':' || !std::iswalpha(w[0])) return LocalDirectoryState::Unknown;
    const wchar_t root[4] = {w[0], L':', L'\\', L'\0'};
    const UINT driveType = GetDriveTypeW(root);
    if (driveType != DRIVE_FIXED && driveType != DRIVE_RAMDISK) return LocalDirectoryState::Unknown;
    if (w.size() >= MAX_PATH) w.insert(0, L"\\\\?\\");
    const DWORD attrs = GetFileAttributesW(w.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) return LocalDirectoryState::NotDirectory;
    return (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 ? LocalDirectoryState::Directory : LocalDirectoryState::NotDirectory;
}

struct ScopedComApartment {
    HRESULT hr;
    ScopedComApartment() : hr(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)) {}
    ~ScopedComApartment() {
        if (SUCCEEDED(hr)) CoUninitialize();
    }
    ScopedComApartment(const ScopedComApartment&) = delete;
    ScopedComApartment& operator=(const ScopedComApartment&) = delete;
};

struct ScopedThreadErrorMode {
    DWORD previous{0};
    bool applied{false};
    ScopedThreadErrorMode() {
        // 读卡器等无介质可移动盘：禁止系统弹出「请插入磁盘」对话框
        applied = SetThreadErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX, &previous) != FALSE;
    }
    ~ScopedThreadErrorMode() {
        if (applied) SetThreadErrorMode(previous, nullptr);
    }
    ScopedThreadErrorMode(const ScopedThreadErrorMode&) = delete;
    ScopedThreadErrorMode& operator=(const ScopedThreadErrorMode&) = delete;
};

} // namespace

// ── 纯解析 ──────────────────────────────────────────────────────────────────

std::vector<uint32_t> SystemRecentFolders::parseMruListEx(const uint8_t* data, size_t size) {
    std::vector<uint32_t> order;
    if (!data) return order;
    std::unordered_set<uint32_t> seen;
    for (size_t off = 0; off + 4 <= size && order.size() < kMaxMruIndices; off += 4) {
        const uint32_t index = readU32(data + off);
        if (index == 0xFFFFFFFFu) break;
        if (seen.insert(index).second) {
            order.push_back(index);
        }
    }
    return order;
}

size_t SystemRecentFolders::validIdListSize(const uint8_t* data, size_t size) noexcept {
    if (!data) return 0;
    size_t off = 0;
    while (off + 2 <= size) {
        const uint16_t cb = readU16(data + off);
        if (cb == 0) {
            return off + 2;
        }
        // SHITEMID.cb 包含自身 2 字节长度字段
        if (cb < 2 || cb > size - off) {
            return 0;
        }
        off += cb;
    }
    return 0;
}

bool SystemRecentFolders::splitLastVisitedValue(const uint8_t* data, size_t size,
                                                std::wstring& outExeName, size_t& outIdListOffset) {
    outExeName.clear();
    outIdListOffset = 0;
    if (!data) return false;
    size_t chars = 0;
    bool terminated = false;
    for (size_t off = 0; off + 2 <= size && chars <= kMaxExeNameChars; off += 2) {
        if (readU16(data + off) == 0) {
            terminated = true;
            break;
        }
        ++chars;
    }
    if (!terminated || chars == 0 || chars > kMaxExeNameChars) return false;

    const size_t idListOffset = (chars + 1) * 2;
    if (idListOffset >= size || validIdListSize(data + idListOffset, size - idListOffset) == 0) {
        return false;
    }
    outExeName.resize(chars);
    for (size_t i = 0; i < chars; ++i) {
        outExeName[i] = static_cast<wchar_t>(readU16(data + i * 2));
    }
    outIdListOffset = idListOffset;
    return true;
}

bool SystemRecentFolders::findShellLinkIdList(const uint8_t* data, size_t size,
                                              size_t& outOffset, size_t& outLength,
                                              uint32_t& outTargetAttributes) noexcept {
    outOffset = 0;
    outLength = 0;
    outTargetAttributes = 0;
    if (!data || size < kShellLinkHeaderSize + 2) return false;
    if (readU32(data) != kShellLinkHeaderSize) return false;
    if (std::memcmp(data + 4, kShellLinkClsid.data(), kShellLinkClsid.size()) != 0) return false;
    const uint32_t flags = readU32(data + 0x14);
    if ((flags & kHasLinkTargetIdList) == 0) return false;

    const size_t idListSize = readU16(data + kShellLinkHeaderSize);
    const size_t idListOffset = kShellLinkHeaderSize + 2;
    if (idListSize < 2 || idListSize > size - idListOffset) return false;
    if (validIdListSize(data + idListOffset, idListSize) == 0) return false;

    outOffset = idListOffset;
    outLength = idListSize;
    outTargetAttributes = readU32(data + 0x18);
    return true;
}

bool SystemRecentFolders::sameProcessName(std::string_view a, std::string_view b) noexcept {
    const std::string_view x = baseName(a);
    const std::string_view y = baseName(b);
    if (x.empty() || x.size() != y.size()) return false;
    for (size_t i = 0; i < x.size(); ++i) {
        const auto cx = static_cast<unsigned char>(x[i]);
        const auto cy = static_cast<unsigned char>(y[i]);
        const auto lx = (cx >= 'A' && cx <= 'Z') ? static_cast<unsigned char>(cx + 32) : cx;
        const auto ly = (cy >= 'A' && cy <= 'Z') ? static_cast<unsigned char>(cy + 32) : cy;
        if (lx != ly) return false;
    }
    return true;
}

std::string SystemRecentFolders::folderKey(std::string_view utf8Path) {
    std::wstring w = toWide(utf8Path);
    for (auto& ch : w) {
        if (ch == L'/') ch = L'\\';
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    while (w.size() > 3 && w.back() == L'\\') {
        w.pop_back();
    }
    return toUtf8(w);
}

std::string SystemRecentFolders::parentFolder(std::string_view utf8Path) {
    std::wstring w = toWide(utf8Path);
    while (w.size() > 3 && isSeparator(w.back())) {
        w.pop_back();
    }
    size_t pos = w.find_last_of(L"\\/");
    if (pos == std::wstring::npos) return {};

    const bool isUnc = w.size() >= 2 && isSeparator(w[0]) && isSeparator(w[1]);
    if (isUnc) {
        // \\server\share 为最小可用目录：其父级 \\server 不是文件夹
        size_t separators = 0;
        for (size_t i = 2; i < pos; ++i) {
            if (isSeparator(w[i])) ++separators;
        }
        if (separators == 0) return {};
        return toUtf8(w.substr(0, pos));
    }
    if (w.size() >= 2 && w[1] == L':') {
        if (w.size() <= 3) return {};  // 盘符根目录没有父目录
        if (pos == 2) return toUtf8(w.substr(0, 3));  // 根目录下的文件：父目录为盘符根（保留结尾分隔符）
    }
    if (pos < 2) return {};
    return toUtf8(w.substr(0, pos));
}

RecentFolderMenuModel SystemRecentFolders::buildMenuModel(std::string_view currentProcess,
                                                          std::string_view toolsAppMemoryPath,
                                                          const std::vector<std::string>& toolsHistory,
                                                          const SystemRecentSnapshot& system,
                                                          size_t maxRecent) {
    RecentFolderMenuModel model;
    std::unordered_set<std::string> seen;
    auto push = [&](std::vector<RecentFolderEntry>& dst, const RecentFolderEntry& entry) -> bool {
        if (entry.path.empty()) return false;
        const std::string key = folderKey(entry.path);
        if (key.empty() || !seen.insert(key).second) return false;
        dst.push_back(entry);
        return true;
    };

    // 1. 当前应用：Tools3000 记忆（含固定工作区）优先，其次 Windows 为该应用记录的上次打开 / 保存位置
    if (!toolsAppMemoryPath.empty()) {
        push(model.thisApp, RecentFolderEntry{std::string(toolsAppMemoryPath), std::string(currentProcess),
                                              RecentFolderSource::ToolsAppMemory});
    }
    std::vector<RecentFolderEntry> otherApps;
    for (const auto& entry : system.appLastVisited) {
        if (!currentProcess.empty() && sameProcessName(entry.processName, currentProcess)) {
            push(model.thisApp, entry);
        } else {
            otherApps.push_back(entry);
        }
    }

    // 2. 其余来源各自已按「最近在前」排序：轮转取头部，保证每个来源最新的位置都排在前面
    std::vector<RecentFolderEntry> history;
    history.reserve(toolsHistory.size());
    for (const auto& path : toolsHistory) {
        history.push_back(RecentFolderEntry{path, {}, RecentFolderSource::ToolsHistory});
    }
    const std::array<const std::vector<RecentFolderEntry>*, 4> sources = {
        &history, &otherApps, &system.savedOrOpened, &system.recentItems};
    std::array<size_t, 4> cursor{};
    while (model.recent.size() < maxRecent) {
        bool consumedAny = false;
        for (size_t i = 0; i < sources.size() && model.recent.size() < maxRecent; ++i) {
            const auto& list = *sources[i];
            while (cursor[i] < list.size()) {
                consumedAny = true;
                if (push(model.recent, list[cursor[i]++])) break;
            }
        }
        if (!consumedAny) break;
    }
    return model;
}

// ── 系统读取 ────────────────────────────────────────────────────────────────

std::string SystemRecentFolders::idListToPath(const uint8_t* data, size_t size) {
    const size_t idListBytes = validIdListSize(data, size);
    if (idListBytes == 0) return {};
    // 复制到独立缓冲区，保证对齐并截断尾随杂项数据
    std::vector<uint8_t> aligned(data, data + idListBytes);
    std::wstring path(32768, L'\0');
    if (!SHGetPathFromIDListEx(reinterpret_cast<PCIDLIST_ABSOLUTE>(aligned.data()),
                               path.data(), static_cast<DWORD>(path.size()), GPFIDL_DEFAULT)) {
        return {};
    }
    path.resize(std::wcslen(path.c_str()));
    return toUtf8(path);
}

std::vector<RecentFolderEntry> SystemRecentFolders::readLastVisitedFolders(HKEY root, const wchar_t* subKey,
                                                                           size_t maxCount) {
    std::vector<RecentFolderEntry> out;
    ScopedRegKey key;
    if (maxCount == 0 || !key.open(root, subKey)) return out;
    std::vector<uint8_t> mru;
    if (!readBinaryValue(key.get(), L"MRUListEx", mru)) return out;

    std::vector<uint8_t> value;
    for (const uint32_t index : parseMruListEx(mru.data(), mru.size())) {
        if (out.size() >= maxCount) break;
        if (!readBinaryValue(key.get(), std::to_wstring(index).c_str(), value)) continue;
        std::wstring exe;
        size_t idListOffset = 0;
        if (!splitLastVisitedValue(value.data(), value.size(), exe, idListOffset)) continue;
        std::string folder = idListToPath(value.data() + idListOffset, value.size() - idListOffset);
        if (folder.empty()) continue;
        out.push_back(RecentFolderEntry{std::move(folder), toUtf8(exe), RecentFolderSource::AppLastVisited});
    }
    return out;
}

std::vector<RecentFolderEntry> SystemRecentFolders::readSavedOrOpenedFolders(HKEY root, const wchar_t* subKey,
                                                                             size_t maxCount) {
    std::vector<RecentFolderEntry> out;
    ScopedRegKey key;
    if (maxCount == 0 || !key.open(root, subKey)) return out;
    std::vector<uint8_t> mru;
    if (!readBinaryValue(key.get(), L"MRUListEx", mru)) return out;

    std::unordered_set<std::string> seen;
    std::vector<uint8_t> value;
    for (const uint32_t index : parseMruListEx(mru.data(), mru.size())) {
        if (out.size() >= maxCount) break;
        if (!readBinaryValue(key.get(), std::to_wstring(index).c_str(), value)) continue;
        std::string folder = parentFolder(idListToPath(value.data(), value.size()));
        if (folder.empty() || !seen.insert(folderKey(folder)).second) continue;
        out.push_back(RecentFolderEntry{std::move(folder), {}, RecentFolderSource::SavedOrOpenedFile});
    }
    return out;
}

std::vector<RecentFolderEntry> SystemRecentFolders::readRecentItemsFolders(const std::wstring& recentDir,
                                                                           size_t maxCount) {
    std::vector<RecentFolderEntry> out;
    if (maxCount == 0 || recentDir.empty()) return out;

    std::wstring base = recentDir;
    while (!base.empty() && isSeparator(base.back())) base.pop_back();
    const std::wstring pattern = base + L"\\*.lnk";

    struct Candidate {
        ULONGLONG writeTime;
        std::wstring name;
    };
    std::vector<Candidate> candidates;
    WIN32_FIND_DATAW fd{};
    HANDLE find = FindFirstFileExW(pattern.c_str(), FindExInfoBasic, &fd, FindExSearchNameMatch,
                                   nullptr, FIND_FIRST_EX_LARGE_FETCH);
    if (find == INVALID_HANDLE_VALUE) return out;
    do {
        if ((fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) continue;
        const ULONGLONG t = (static_cast<ULONGLONG>(fd.ftLastWriteTime.dwHighDateTime) << 32) |
                            fd.ftLastWriteTime.dwLowDateTime;
        candidates.push_back(Candidate{t, fd.cFileName});
    } while (candidates.size() < kMaxRecentShortcutsEnumerated && FindNextFileW(find, &fd));
    FindClose(find);

    const size_t scanCount = (std::min)(candidates.size(), maxCount * kRecentShortcutScanFactor);
    std::partial_sort(candidates.begin(), candidates.begin() + static_cast<std::ptrdiff_t>(scanCount),
                      candidates.end(), [](const Candidate& a, const Candidate& b) {
                          return a.writeTime > b.writeTime;
                      });

    const std::string recentKey = folderKey(toUtf8(base));
    std::unordered_set<std::string> seen;
    std::vector<uint8_t> bytes;
    for (size_t i = 0; i < scanCount && out.size() < maxCount; ++i) {
        if (!readSmallFile(base + L"\\" + candidates[i].name, bytes)) continue;
        size_t offset = 0;
        size_t length = 0;
        uint32_t attributes = 0;
        if (!findShellLinkIdList(bytes.data(), bytes.size(), offset, length, attributes)) continue;
        const std::string target = idListToPath(bytes.data() + offset, length);
        if (target.empty()) continue;
        bool isDirectory = (attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        if (attributes == 0) {
            // 少数第三方写入的快捷方式头部未记录目标属性：仅对本地固定盘回查，无法判定时按文件处理（取父目录必为文件夹）
            isDirectory = localDirectoryState(target) == LocalDirectoryState::Directory;
        }
        std::string folder = isDirectory ? target : parentFolder(target);
        if (folder.empty()) continue;
        const std::string key = folderKey(folder);
        if (isSameOrUnderFolderKey(key, recentKey) || !seen.insert(key).second) continue;
        out.push_back(RecentFolderEntry{std::move(folder), {}, RecentFolderSource::RecentItems});
    }
    return out;
}

bool SystemRecentFolders::isWindowsRecentTrackingAllowed() {
    DWORD value = 0;
    if (readDword(HKEY_CURRENT_USER, kExplorerPoliciesKey, L"NoRecentDocsHistory", value) && value != 0) {
        return false;
    }
    value = 0;
    if (readDword(HKEY_LOCAL_MACHINE, kExplorerPoliciesKey, L"NoRecentDocsHistory", value) && value != 0) {
        return false;
    }
    value = 1;
    if (readDword(HKEY_CURRENT_USER, kExplorerAdvancedKey, L"Start_TrackDocs", value) && value == 0) {
        return false;
    }
    return true;
}

bool SystemRecentFolders::looksAvailable(const std::string& utf8Folder) {
    std::wstring w = toWide(utf8Folder);
    if (w.size() >= 2 && isSeparator(w[0]) && isSeparator(w[1])) {
        return true;  // UNC：不触碰网络，避免离线共享导致数秒挂起
    }
    if (w.size() < 2 || w[1] != L':' || !std::iswalpha(w[0])) {
        return false;
    }
    const wchar_t root[4] = {w[0], L':', L'\\', L'\0'};
    switch (GetDriveTypeW(root)) {
        case DRIVE_REMOTE:
        case DRIVE_CDROM:
            return true;
        case DRIVE_FIXED:
        case DRIVE_RAMDISK:
        case DRIVE_REMOVABLE: {
            if (w.size() >= MAX_PATH) {
                w.insert(0, L"\\\\?\\");
            }
            const DWORD attrs = GetFileAttributesW(w.c_str());
            return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
        }
        default:
            return false;
    }
}

SystemRecentSnapshot SystemRecentFolders::collect(size_t maxPerSource) {
    SystemRecentSnapshot snapshot;
    if (maxPerSource == 0 || !isWindowsRecentTrackingAllowed()) return snapshot;

    ScopedComApartment com;
    ScopedThreadErrorMode errorMode;
    const std::string tempKey = longTempFolderKey();
    auto keepAvailable = [&](std::vector<RecentFolderEntry> entries) {
        entries.erase(std::remove_if(entries.begin(), entries.end(), [&](const RecentFolderEntry& e) {
                          // 邮件附件、压缩包预览等临时目录不是用户想回到的位置
                          if (!tempKey.empty() && isSameOrUnderFolderKey(folderKey(e.path), tempKey)) return true;
                          return !looksAvailable(e.path);
                      }),
                      entries.end());
        return entries;
    };

    snapshot.appLastVisited =
        keepAvailable(readLastVisitedFolders(HKEY_CURRENT_USER, kLastVisitedKey, maxPerSource));
    snapshot.savedOrOpened =
        keepAvailable(readSavedOrOpenedFolders(HKEY_CURRENT_USER, kOpenSaveAllTypesKey, maxPerSource));

    wchar_t recentDir[MAX_PATH] = {};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_RECENT, nullptr, SHGFP_TYPE_CURRENT, recentDir))) {
        snapshot.recentItems = keepAvailable(readRecentItemsFolders(recentDir, maxPerSource));
    }
    return snapshot;
}

// ── 缓存入口 ────────────────────────────────────────────────────────────────

SystemRecentFolders& SystemRecentFolders::instance() {
    static SystemRecentFolders s_instance;
    return s_instance;
}

SystemRecentSnapshot SystemRecentFolders::snapshot(uint32_t maxAgeMs) {
    {
        std::lock_guard lock(m_mutex);
        if (m_hasCache && GetTickCount64() - m_cacheTick <= maxAgeMs) {
            return m_cache;
        }
    }
    SystemRecentSnapshot fresh = collect();
    std::lock_guard lock(m_mutex);
    m_cache = fresh;
    m_cacheTick = GetTickCount64();
    m_hasCache = true;
    return fresh;
}

void SystemRecentFolders::invalidate() {
    std::lock_guard lock(m_mutex);
    m_hasCache = false;
}

} // namespace tools3000::dialog
