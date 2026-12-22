#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// VolumeMountPolicy.h — Windows 卷身份与目录挂载点发现单一事实源 (SSOT, Issue #401)
//
// 职责：
//   1. 通过 FindFirstVolumeW / FindNextVolumeW + GetVolumePathNamesForVolumeNameW
//      统一发现全部本地固定卷，既涵盖传统盘符卷（C:\、D:\），也涵盖仅挂载到 NTFS
//      空目录、无独立盘符的本地卷（例如 C:\Users\<user>\work\）；
//   2. 遵循 Everything 1.5 无重复策略：若同一物理卷同时具备盘符与目录挂载点，
//      默认仅按盘符索引一次；仅当卷无独立盘符时，自动选取最短主目录挂载路径索引；
//      自动跳过无任何挂载路径的系统隐藏分区（EFI / Recovery）；
//   3. 提供纯内存可测的 Volume GUID 128-bit 解析、挂载根路径归一化、多级祖先路径
//      分段提取与排除卷键解析，供 SearchService 与 SearchPlugin 双向复用零漂移。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_COMMON_VOLUMEMOUNTPOLICY_H
#define TOOLS3000_COMMON_VOLUMEMOUNTPOLICY_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>
#include <cwctype>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::common::volume_mount {

/// 规范化卷身份描述符：彻底解耦「设备句柄路径」与「用户可见逻辑挂载根路径」
struct VolumeDescriptor {
    /// 带尾反斜杠的 Volume GUID 路径（如 "\\?\Volume{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}\"），虚拟/回退卷可为空
    std::wstring volumeGuid;
    /// 传给 CreateFileW 打开卷设备句柄的路径（去尾反斜杠的 "\\?\Volume{...}" 或回退 "\\.\X:"）
    std::wstring devicePath;
    /// 规范化用户访问逻辑根路径，始终带尾反斜杠（盘符卷 "C:\"，目录挂载卷 "C:\Users\alice\work\"）
    std::wstring mountRoot;
    /// 独立盘符 ('A'..'Z')；仅目录挂载、无盘符卷为 '\0'
    char driveLetter = 0;
    /// 逻辑挂载根所在宿主盘符 ('A'..'Z')；盘符卷等于 driveLetter，挂载卷为 mountRoot[0]
    char hostDriveLetter = 0;
    /// 全局稳定卷键（ASCII/UTF-8）：盘符卷为 "C"，目录挂载卷为小写去尾斜杠挂载路径（如 "c:\users\alice\work"）
    std::string volumeKey;
    /// 128-bit 二进制 Volume GUID（可直接零拷贝存入 EASYDB03 16 字节预留槽位）
    std::array<uint8_t, 16> guidBytes{};
    bool hasGuidBytes = false;
    UINT driveType = DRIVE_UNKNOWN;
    std::wstring fileSystem;
    std::wstring volumeLabel;
    uint64_t totalBytes = 0;
    uint64_t freeBytes = 0;

    [[nodiscard]] bool isMountPointVolume() const noexcept {
        return driveLetter == 0 && !mountRoot.empty();
    }
};

[[nodiscard]] inline char toUpperAsciiDrive(wchar_t ch) noexcept {
    if (ch >= L'a' && ch <= L'z') return static_cast<char>(ch - (L'a' - L'A'));
    if (ch >= L'A' && ch <= L'Z') return static_cast<char>(ch);
    return 0;
}

[[nodiscard]] inline char toUpperAsciiDrive(char ch) noexcept {
    if (ch >= 'a' && ch <= 'z') return static_cast<char>(ch - ('a' - 'A'));
    if (ch >= 'A' && ch <= 'Z') return ch;
    return 0;
}

/// 将任意 UTF-16 宽串安全转为 UTF-8（独立无外部依赖，兼容长路径与非 ASCII 用户名）
[[nodiscard]] inline std::string wideToUtf8(std::wstring_view ws) {
    if (ws.empty()) return {};
    const int needed = WideCharToMultiByte(
        CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), nullptr, 0, nullptr, nullptr);
    if (needed <= 0) return {};
    std::string out(static_cast<size_t>(needed), '\0');
    WideCharToMultiByte(
        CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), out.data(), needed, nullptr, nullptr);
    return out;
}

[[nodiscard]] inline std::wstring utf8ToWide(std::string_view s) {
    if (s.empty()) return {};
    const int needed = MultiByteToWideChar(
        CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(
        CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), needed);
    return out;
}

/// 剥离 "\\?\" 前缀并将斜杠统一为 '\'、盘符大写、折叠重复斜杠，始终以单个 '\' 结尾
[[nodiscard]] inline std::wstring normalizeMountRoot(std::wstring_view raw) {
    while (!raw.empty() && std::iswspace(raw.front())) raw.remove_prefix(1);
    while (!raw.empty() && std::iswspace(raw.back())) raw.remove_suffix(1);
    if (raw.size() >= 4 &&
        (raw.starts_with(L"\\\\?\\") || raw.starts_with(L"\\\\.\\"))) {
        // 拒绝裸 Volume GUID 路径被当作用户逻辑挂载路径
        if (raw.size() >= 11 && _wcsnicmp(raw.data() + 4, L"Volume{", 7) == 0) {
            return {};
        }
        raw.remove_prefix(4);
    }
    if (raw.size() < 2 || raw[1] != L':') {
        return {};
    }
    const char drv = toUpperAsciiDrive(raw[0]);
    if (drv == 0) {
        return {};
    }

    std::wstring out;
    out.reserve(raw.size() + 2);
    out.push_back(static_cast<wchar_t>(drv));
    out.push_back(L':');

    bool prevSlash = false;
    for (size_t i = 2; i < raw.size(); ++i) {
        wchar_t ch = raw[i];
        if (ch == L'/') ch = L'\\';
        if (ch == L'\\') {
            if (!prevSlash) {
                out.push_back(L'\\');
                prevSlash = true;
            }
        } else {
            if (out.size() == 2) {
                // "C:work" 非常规相对路径拒绝，避免误认相对路径为挂载点
                return {};
            }
            out.push_back(ch);
            prevSlash = false;
        }
    }
    if (out.size() == 2) {
        out.push_back(L'\\');
    } else if (out.back() != L'\\') {
        out.push_back(L'\\');
    }
    return out;
}

/// 判断规范化后的挂载路径是否为传统盘符根目录（严格形如 "X:\"）
[[nodiscard]] inline bool isDriveLetterRoot(std::wstring_view normalizedRoot) noexcept {
    return normalizedRoot.size() == 3 &&
           toUpperAsciiDrive(normalizedRoot[0]) != 0 &&
           normalizedRoot[1] == L':' &&
           normalizedRoot[2] == L'\\';
}

/// 去除尾部 '\'（保留传统盘符根 "C:\" 或转为 "C:\Users\alice\work"）用于展示与比较
[[nodiscard]] inline std::wstring formatMountDisplayPath(std::wstring_view normalizedRoot) {
    if (normalizedRoot.empty()) return {};
    if (isDriveLetterRoot(normalizedRoot)) {
        return std::wstring(normalizedRoot);
    }
    std::wstring s(normalizedRoot);
    while (s.size() > 3 && s.back() == L'\\') {
        s.pop_back();
    }
    return s;
}

/// 生成跨模块一致的稳定卷主键（盘符卷 "C"，目录挂载卷小写挂载根不含尾斜杠如 "c:\users\alice\work"）
[[nodiscard]] inline std::string makeVolumeKey(char driveLetter, std::wstring_view mountRoot) {
    const char up = toUpperAsciiDrive(driveLetter);
    if (up != 0) {
        return std::string(1, up);
    }
    const std::wstring norm = normalizeMountRoot(mountRoot);
    if (norm.empty()) return {};
    if (isDriveLetterRoot(norm)) {
        return std::string(1, toUpperAsciiDrive(norm[0]));
    }
    std::wstring disp = formatMountDisplayPath(norm);
    for (wchar_t& ch : disp) {
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    return wideToUtf8(disp);
}

/// 解析用户或配置文件中的任意排除令牌（支持 "D" / "d:" / "D:\" 以及挂载路径 "C:\Users\alice\work\"）
[[nodiscard]] inline std::optional<std::string> normalizeExcludeVolumeToken(std::string_view raw) {
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.front()))) raw.remove_prefix(1);
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) raw.remove_suffix(1);
    if (raw.empty()) return std::nullopt;

    // 1. 单字母盘符形态："D" / "d:" / "D:\" / "D:/"
    const char firstDrv = toUpperAsciiDrive(raw.front());
    if (firstDrv != 0) {
        if (raw.size() == 1) {
            return std::string(1, firstDrv);
        }
        if (raw.size() == 2 && (raw[1] == ':' || raw[1] == '\\' || raw[1] == '/')) {
            return std::string(1, firstDrv);
        }
        if (raw.size() == 3 && raw[1] == ':' && (raw[2] == '\\' || raw[2] == '/')) {
            return std::string(1, firstDrv);
        }
    }

    // 2. 目录挂载卷路径形态（至少包含 "X:\subdir"）
    const std::wstring wide = utf8ToWide(raw);
    const std::wstring norm = normalizeMountRoot(wide);
    if (norm.empty()) return std::nullopt;
    if (isDriveLetterRoot(norm)) {
        return std::string(1, toUpperAsciiDrive(norm[0]));
    }
    return makeVolumeKey(0, norm);
}

[[nodiscard]] inline bool isDriveLetterVolumeKey(std::string_view volumeKey) noexcept {
    return volumeKey.size() == 1 && toUpperAsciiDrive(volumeKey[0]) != 0;
}

/// 将 "\\?\Volume{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}\" 解析为 16 字节二进制 GUID
[[nodiscard]] inline bool parseVolumeGuidBytes(
    std::wstring_view guidPath,
    std::array<uint8_t, 16>& outBytes) noexcept {
    outBytes.fill(0);
    const size_t openBrace = guidPath.find(L'{');
    const size_t closeBrace = guidPath.find(L'}');
    if (openBrace == std::wstring_view::npos || closeBrace == std::wstring_view::npos ||
        closeBrace <= openBrace + 1) {
        return false;
    }
    const std::wstring_view hexPart = guidPath.substr(openBrace + 1, closeBrace - openBrace - 1);
    auto hexVal = [](wchar_t c) noexcept -> int {
        if (c >= L'0' && c <= L'9') return c - L'0';
        if (c >= L'a' && c <= L'f') return 10 + (c - L'a');
        if (c >= L'A' && c <= L'F') return 10 + (c - L'A');
        return -1;
    };
    uint8_t nibbles[32]{};
    size_t n = 0;
    for (wchar_t c : hexPart) {
        if (c == L'-') continue;
        const int v = hexVal(c);
        if (v < 0 || n >= 32) return false;
        nibbles[n++] = static_cast<uint8_t>(v);
    }
    if (n != 32) return false;
    for (size_t i = 0; i < 16; ++i) {
        outBytes[i] = static_cast<uint8_t>((nibbles[i * 2] << 4) | nibbles[i * 2 + 1]);
    }
    return true;
}

/// 从 Volume GUID 路径生成 CreateFileW 所需的设备路径（去掉末尾反斜杠）
[[nodiscard]] inline std::wstring volumeGuidToDevicePath(std::wstring_view volumeGuid) {
    std::wstring dev(volumeGuid);
    while (!dev.empty() && dev.back() == L'\\') {
        dev.pop_back();
    }
    return dev;
}

/// Everything 1.5 去重策略纯裁决：
///   - 同一卷同时有盘符与目录挂载点 -> 盘符优先（仅按盘符索引一次，杜绝重复搜索结果）；
///   - 仅挂载到 NTFS 目录、无独立盘符 -> 选取最短主挂载路径（长度升序，小写字典序平局决胜）；
///   - 无任何挂载路径（EFI/恢复分区） -> 返回空串跳过。
[[nodiscard]] inline std::wstring selectPrimaryMountPath(
    const std::vector<std::wstring>& rawMountPaths,
    bool& outHasDriveLetter,
    char& outDriveLetter) {
    outHasDriveLetter = false;
    outDriveLetter = 0;

    std::vector<std::wstring> driveRoots;
    std::vector<std::wstring> dirMounts;
    for (const auto& raw : rawMountPaths) {
        const std::wstring norm = normalizeMountRoot(raw);
        if (norm.empty()) continue;
        if (isDriveLetterRoot(norm)) {
            driveRoots.push_back(norm);
        } else {
            dirMounts.push_back(norm);
        }
    }

    if (!driveRoots.empty()) {
        std::sort(driveRoots.begin(), driveRoots.end());
        outHasDriveLetter = true;
        outDriveLetter = toUpperAsciiDrive(driveRoots.front()[0]);
        return driveRoots.front();
    }

    if (!dirMounts.empty()) {
        std::sort(dirMounts.begin(), dirMounts.end(), [](const std::wstring& a, const std::wstring& b) {
            if (a.size() != b.size()) return a.size() < b.size();
            return _wcsicmp(a.c_str(), b.c_str()) < 0;
        });
        outHasDriveLetter = false;
        outDriveLetter = 0;
        return dirMounts.front();
    }

    return {};
}

/// 判断原始路径是否为 UNC 网络路径（支持 \\server\share、//server/share、\\?\UNC\server\share）
[[nodiscard]] inline bool isUncPath(std::wstring_view raw) noexcept {
    while (!raw.empty() && std::iswspace(raw.front())) raw.remove_prefix(1);
    while (!raw.empty() && std::iswspace(raw.back())) raw.remove_suffix(1);
    if (raw.size() >= 8 &&
        (raw.starts_with(L"\\\\?\\UNC\\") || raw.starts_with(L"\\\\?\\unc\\") ||
         raw.starts_with(L"\\\\.\\UNC\\") || raw.starts_with(L"\\\\.\\unc\\"))) {
        return true;
    }
    if (raw.size() >= 3 &&
        ((raw[0] == L'\\' && raw[1] == L'\\') || (raw[0] == L'/' && raw[1] == L'/'))) {
        const wchar_t third = raw[2];
        return third != L'?' && third != L'.' && third != L'\\' && third != L'/';
    }
    return false;
}

/// 判断规范化后的根路径是否为 UNC 根路径（形如 "\\server\share\..."）
[[nodiscard]] inline bool isUncNormalizedRoot(std::wstring_view normalizedRoot) noexcept {
    return normalizedRoot.size() >= 5 &&
           normalizedRoot[0] == L'\\' &&
           normalizedRoot[1] == L'\\' &&
           normalizedRoot[2] != L'\\' &&
           normalizedRoot[2] != L'?' &&
           normalizedRoot[2] != L'.';
}

/// 统一规范化网络盘/UNC/自定义目录索引根路径（始终以单个 '\' 结尾）：
///   - "z:" / "Z:\" / "\\?\Z:\"        -> "Z:\"
///   - "D:/Work/Proj"                  -> "D:\Work\Proj\"
///   - "\\192.168.1.10\Media"          -> "\\192.168.1.10\Media\"
///   - "//nas/share/sub/"              -> "\\nas\share\sub\"
///   - "\\?\UNC\nas\share\sub"         -> "\\nas\share\sub\"
/// 拒绝相对路径、裸服务器名（无共享名）、包含 "."/".." 遍历段或非法路径。
[[nodiscard]] inline std::wstring normalizeFolderRoot(std::wstring_view raw) {
    while (!raw.empty() && std::iswspace(raw.front())) raw.remove_prefix(1);
    while (!raw.empty() && std::iswspace(raw.back())) raw.remove_suffix(1);
    if (raw.empty()) return {};

    // 1. UNC 网络路径分支
    if (isUncPath(raw)) {
        std::wstring_view body = raw;
        if (body.size() >= 8 &&
            (_wcsnicmp(body.data(), L"\\\\?\\UNC\\", 8) == 0 ||
             _wcsnicmp(body.data(), L"\\\\.\\UNC\\", 8) == 0)) {
            body.remove_prefix(8);
        } else {
            body.remove_prefix(2);
        }

        std::vector<std::wstring> parts;
        std::wstring cur;
        for (wchar_t ch : body) {
            if (ch == L'/' || ch == L'\\') {
                if (!cur.empty()) {
                    if (cur == L"." || cur == L"..") return {};
                    parts.push_back(std::move(cur));
                    cur.clear();
                }
            } else {
                cur.push_back(ch);
            }
        }
        if (!cur.empty()) {
            if (cur == L"." || cur == L"..") return {};
            parts.push_back(std::move(cur));
        }
        // UNC 必须至少包含 <server> 和 <share> 两段
        if (parts.size() < 2) return {};

        std::wstring out = L"\\\\";
        for (const auto& seg : parts) {
            out.append(seg);
            out.push_back(L'\\');
        }
        return out;
    }

    // 2. 本地盘符或映射网络盘符分支（复用 normalizeMountRoot 并校验无 '.'/'..' 遍历段）
    const std::wstring norm = normalizeMountRoot(raw);
    if (norm.empty()) return {};
    size_t pos = 3;
    while (pos < norm.size()) {
        const size_t slash = norm.find(L'\\', pos);
        const size_t end = (slash == std::wstring::npos) ? norm.size() : slash;
        const std::wstring_view seg(norm.data() + pos, end - pos);
        if (seg == L"." || seg == L"..") return {};
        if (slash == std::wstring::npos) break;
        pos = slash + 1;
    }
    return norm;
}

/// 格式化文件夹根路径供 UI 与外部卷键使用：
///   - "Z:\" -> "Z:\"
///   - "D:\Work\" -> "D:\Work"
///   - "\\nas\media\" -> "\\nas\media"
///   - "\\nas\media\sub\" -> "\\nas\media\sub"
[[nodiscard]] inline std::wstring formatFolderDisplayPath(std::wstring_view normalizedRoot) {
    if (normalizedRoot.empty()) return {};
    if (isDriveLetterRoot(normalizedRoot)) {
        return std::wstring(normalizedRoot);
    }
    std::wstring s(normalizedRoot);
    while (s.size() > 2 && s.back() == L'\\') {
        s.pop_back();
    }
    return s;
}

/// 从规范化 UNC 路径提取主机名与共享名（如 "\\192.168.1.10\Media\Sub\" -> server="192.168.1.10", share="Media"）
[[nodiscard]] inline bool extractUncServerAndShare(
    std::wstring_view normalizedRoot,
    std::wstring& outServer,
    std::wstring& outShare) {
    outServer.clear();
    outShare.clear();
    if (!isUncNormalizedRoot(normalizedRoot)) return false;
    const size_t firstSlash = normalizedRoot.find(L'\\', 2);
    if (firstSlash == std::wstring_view::npos || firstSlash <= 2) return false;
    const size_t secondSlash = normalizedRoot.find(L'\\', firstSlash + 1);
    const size_t shareEnd = (secondSlash == std::wstring_view::npos) ? normalizedRoot.size() : secondSlash;
    if (shareEnd <= firstSlash + 1) return false;
    outServer.assign(normalizedRoot.substr(2, firstSlash - 2));
    outShare.assign(normalizedRoot.substr(firstSlash + 1, shareEnd - firstSlash - 1));
    return true;
}

/// 生成外部文件夹 / 网络盘 / UNC 索引卷的全球唯一稳定卷键（固定 "ext:" 前缀，彻底隔离于本地 NTFS 卷键）：
///   - "Z:\"                 -> "ext:z:"
///   - "D:\Projects\"        -> "ext:d:\projects"
///   - "\\NAS\Media\Movies\" -> "ext:\\nas\media\movies"
[[nodiscard]] inline std::string makeExternalFolderVolumeKey(std::wstring_view rawOrNormalizedRoot) {
    const std::wstring norm = normalizeFolderRoot(rawOrNormalizedRoot);
    if (norm.empty()) return {};
    std::wstring keyBody;
    if (isDriveLetterRoot(norm)) {
        keyBody.push_back(static_cast<wchar_t>(std::towlower(norm[0])));
        keyBody.push_back(L':');
    } else {
        keyBody = formatFolderDisplayPath(norm);
        for (wchar_t& ch : keyBody) {
            ch = static_cast<wchar_t>(std::towlower(ch));
        }
    }
    return std::string("ext:") + wideToUtf8(keyBody);
}

[[nodiscard]] inline bool isExternalFolderVolumeKey(std::string_view volumeKey) noexcept {
    return volumeKey.size() > 4 && volumeKey.starts_with("ext:");
}

/// 判定规范化根 childRoot 是否位于 ancestorRoot 之内（相同或为其子目录，大小写不敏感）
[[nodiscard]] inline bool isPathWithinRoot(
    std::wstring_view childNormalizedRoot,
    std::wstring_view ancestorNormalizedRoot) noexcept {
    if (childNormalizedRoot.empty() || ancestorNormalizedRoot.empty()) return false;
    if (childNormalizedRoot.size() < ancestorNormalizedRoot.size()) return false;
    return _wcsnicmp(childNormalizedRoot.data(),
                     ancestorNormalizedRoot.data(),
                     ancestorNormalizedRoot.size()) == 0;
}

/// 将规范化挂载根或 UNC 根拆分为有序目录段（供 MftParserQuery 折叠 rootClauseMask）：
///   "C:\"                  -> ["C"]
///   "C:\Users\alice\work\" -> ["C", "Users", "alice", "work"]
///   "\\NAS\Media\Movies\"  -> ["NAS", "Media", "Movies"]
[[nodiscard]] inline std::vector<std::wstring> splitMountRootSegments(std::wstring_view mountRoot) {
    std::vector<std::wstring> segs;
    const std::wstring norm = normalizeFolderRoot(mountRoot);
    if (norm.empty()) return segs;
    if (isUncNormalizedRoot(norm)) {
        size_t pos = 2;
        while (pos < norm.size()) {
            const size_t slash = norm.find(L'\\', pos);
            const size_t end = (slash == std::wstring::npos) ? norm.size() : slash;
            if (end > pos) {
                segs.emplace_back(norm.substr(pos, end - pos));
            }
            if (slash == std::wstring::npos) break;
            pos = slash + 1;
        }
        return segs;
    }
    // 首段保持与旧 driveW 一致的单字母盘符（不含 ':'）
    segs.emplace_back(1, norm[0]);
    size_t pos = 3;  // 跳过 "X:\"
    while (pos < norm.size()) {
        const size_t slash = norm.find(L'\\', pos);
        const size_t end = (slash == std::wstring::npos) ? norm.size() : slash;
        if (end > pos) {
            segs.emplace_back(norm.substr(pos, end - pos));
        }
        if (slash == std::wstring::npos) break;
        pos = slash + 1;
    }
    return segs;
}

/// 构造传统盘符卷描述符（测试、网络盘或未通过 Volume API 发现的回退卷使用）
[[nodiscard]] inline VolumeDescriptor makeDriveVolumeDescriptor(char driveLetter) {
    VolumeDescriptor desc{};
    const char up = toUpperAsciiDrive(driveLetter);
    if (up == 0) return desc;
    desc.driveLetter = up;
    desc.hostDriveLetter = up;
    desc.mountRoot = {static_cast<wchar_t>(up), L':', L'\\'};
    desc.devicePath = {L'\\', L'\\', L'.', L'\\', static_cast<wchar_t>(up), L':'};
    desc.volumeKey = std::string(1, up);

    wchar_t guidBuf[MAX_PATH]{};
    if (GetVolumeNameForVolumeMountPointW(desc.mountRoot.c_str(), guidBuf, static_cast<DWORD>(std::size(guidBuf)))) {
        desc.volumeGuid = guidBuf;
        desc.devicePath = volumeGuidToDevicePath(desc.volumeGuid);
        desc.hasGuidBytes = parseVolumeGuidBytes(desc.volumeGuid, desc.guidBytes);
    }
    return desc;
}

/// 查询指定 Volume GUID 的所有 NTFS 挂载路径（支持长路径动态扩容）
[[nodiscard]] inline std::vector<std::wstring> queryVolumeMountPaths(std::wstring_view volumeGuid) {
    std::vector<std::wstring> paths;
    if (volumeGuid.empty()) return paths;
    const std::wstring guidStr(volumeGuid);

    DWORD bufChars = 512;
    std::vector<wchar_t> buf(bufChars, L'\0');
    DWORD needed = 0;
    BOOL ok = GetVolumePathNamesForVolumeNameW(guidStr.c_str(), buf.data(), bufChars, &needed);
    if (!ok && GetLastError() == ERROR_MORE_DATA && needed > bufChars && needed <= 65536) {
        buf.assign(needed + 2, L'\0');
        ok = GetVolumePathNamesForVolumeNameW(guidStr.c_str(), buf.data(), static_cast<DWORD>(buf.size()), &needed);
    }
    if (!ok) return paths;

    const wchar_t* p = buf.data();
    while (*p != L'\0') {
        const size_t len = wcslen(p);
        if (len > 0) {
            paths.emplace_back(p, len);
        }
        p += len + 1;
    }
    return paths;
}

/// 填充卷文件系统、卷标与容量信息（仅元数据查询，低开销且兼容无盘符目录挂载卷）
inline void populateVolumeMetadata(VolumeDescriptor& desc) noexcept {
    const wchar_t* queryRoot = !desc.volumeGuid.empty()
        ? desc.volumeGuid.c_str()
        : desc.mountRoot.c_str();
    if (!queryRoot || *queryRoot == L'\0') return;

    wchar_t labelBuf[MAX_PATH + 1]{};
    wchar_t fsBuf[MAX_PATH + 1]{};
    if (GetVolumeInformationW(
            queryRoot,
            labelBuf,
            MAX_PATH,
            nullptr,
            nullptr,
            nullptr,
            fsBuf,
            MAX_PATH)) {
        desc.volumeLabel = labelBuf;
        desc.fileSystem = fsBuf;
    }

    ULARGE_INTEGER freeBytesAvail{};
    ULARGE_INTEGER totalBytes{};
    ULARGE_INTEGER totalFree{};
    if (GetDiskFreeSpaceExW(queryRoot, &freeBytesAvail, &totalBytes, &totalFree)) {
        desc.totalBytes = totalBytes.QuadPart;
        desc.freeBytes = totalFree.QuadPart;
    }
}

/// 枚举本机全部固定卷（传统盘符 DRIVE_FIXED + 无盘符目录挂载 DRIVE_FIXED 卷）。
/// - isolatedOnlyDrive != '\0' 时严格隔离仅返回该盘符（供 E2E 隔离测试使用）；
/// - includeDriveLetterFallback 为 true 时同时兜底合并 GetLogicalDrives() 发现的 DRIVE_FIXED（如 subst/RAMDisk）。
[[nodiscard]] inline std::vector<VolumeDescriptor> enumerateLocalFixedVolumes(
    char isolatedOnlyDrive = '\0',
    bool populateStats = false,
    bool includeDriveLetterFallback = true) {
    std::vector<VolumeDescriptor> out;
    const char onlyDrive = toUpperAsciiDrive(isolatedOnlyDrive);

    std::unordered_set<std::string> seenKeys;
    std::array<bool, 26> seenDriveLetters{};

    wchar_t volGuidBuf[MAX_PATH]{};
    HANDLE hFind = FindFirstVolumeW(volGuidBuf, static_cast<DWORD>(std::size(volGuidBuf)));
    if (hFind != INVALID_HANDLE_VALUE) {
        do {
            const std::wstring volGuid(volGuidBuf);
            const auto rawPaths = queryVolumeMountPaths(volGuid);
            if (rawPaths.empty()) continue;

            bool hasDrive = false;
            char driveLetter = 0;
            const std::wstring primaryMount = selectPrimaryMountPath(rawPaths, hasDrive, driveLetter);
            if (primaryMount.empty()) continue;

            if (onlyDrive != 0) {
                if (!hasDrive || driveLetter != onlyDrive) continue;
            }

            UINT dtype = GetDriveTypeW(volGuid.c_str());
            if (dtype == DRIVE_UNKNOWN || dtype == DRIVE_NO_ROOT_DIR) {
                dtype = GetDriveTypeW(primaryMount.c_str());
            }
            if (dtype != DRIVE_FIXED) continue;

            VolumeDescriptor desc{};
            desc.volumeGuid = volGuid;
            desc.devicePath = volumeGuidToDevicePath(volGuid);
            desc.mountRoot = primaryMount;
            desc.driveLetter = hasDrive ? driveLetter : 0;
            desc.hostDriveLetter = toUpperAsciiDrive(primaryMount[0]);
            desc.volumeKey = makeVolumeKey(desc.driveLetter, desc.mountRoot);
            desc.hasGuidBytes = parseVolumeGuidBytes(volGuid, desc.guidBytes);
            desc.driveType = dtype;

            if (desc.volumeKey.empty() || !seenKeys.insert(desc.volumeKey).second) {
                continue;
            }
            if (hasDrive && driveLetter >= 'A' && driveLetter <= 'Z') {
                seenDriveLetters[static_cast<size_t>(driveLetter - 'A')] = true;
            }
            if (populateStats) {
                populateVolumeMetadata(desc);
            }
            out.push_back(std::move(desc));
        } while (FindNextVolumeW(hFind, volGuidBuf, static_cast<DWORD>(std::size(volGuidBuf))));
        FindVolumeClose(hFind);
    }

    // 兜底补齐 GetLogicalDrives() 中未被 FindFirstVolumeW 覆盖的 DRIVE_FIXED（如虚拟/subst 盘）
    if (includeDriveLetterFallback) {
        const DWORD mask = GetLogicalDrives();
        for (char d = 'A'; d <= 'Z'; ++d) {
            if (onlyDrive != 0 && d != onlyDrive) continue;
            if (!(mask & (1u << (d - 'A')))) continue;
            if (seenDriveLetters[static_cast<size_t>(d - 'A')]) continue;
            const std::wstring root{static_cast<wchar_t>(d), L':', L'\\'};
            const UINT dtype = GetDriveTypeW(root.c_str());
            if (dtype != DRIVE_FIXED) continue;

            VolumeDescriptor desc = makeDriveVolumeDescriptor(d);
            desc.driveType = dtype;
            if (desc.volumeKey.empty() || !seenKeys.insert(desc.volumeKey).second) continue;
            if (populateStats) {
                populateVolumeMetadata(desc);
            }
            out.push_back(std::move(desc));
        }
    }

    // 稳定排序：盘符卷在前按字母序，无盘符目录挂载卷在后按路径字典序
    std::sort(out.begin(), out.end(), [](const VolumeDescriptor& a, const VolumeDescriptor& b) {
        const bool aIsMount = a.isMountPointVolume();
        const bool bIsMount = b.isMountPointVolume();
        if (aIsMount != bIsMount) return !aIsMount;
        return _wcsicmp(a.mountRoot.c_str(), b.mountRoot.c_str()) < 0;
    });
    return out;
}

/// 枚举本机无盘符固定目录挂载卷（仅返回 isMountPointVolume() == true 的条目，供 SearchPlugin::getDrives 追加展示）
[[nodiscard]] inline std::vector<VolumeDescriptor> enumerateMountPointFixedVolumes(bool populateStats = true) {
    auto all = enumerateLocalFixedVolumes('\0', populateStats, /*includeDriveLetterFallback=*/false);
    std::vector<VolumeDescriptor> mounts;
    for (auto& v : all) {
        if (v.isMountPointVolume()) {
            mounts.push_back(std::move(v));
        }
    }
    return mounts;
}

}  // namespace tools3000::common::volume_mount

#endif  // TOOLS3000_COMMON_VOLUMEMOUNTPOLICY_H
