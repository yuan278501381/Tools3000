// ─────────────────────────────────────────────────────────────────────────────
// FileManagerLauncher.cpp — 全域统一第三方文件管理器策略引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/FileManagerLauncher.h"

#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <objbase.h>
#include <oleauto.h>
#include <exdisp.h>
#include <servprov.h>
// 确保解析 <shldisp.h> 时 IShellDispatch2::ShellExecute 永远不受 <shellapi.h> UNICODE 宏污染
#pragma push_macro("ShellExecute")
#undef ShellExecute
#include <shldisp.h>
#pragma pop_macro("ShellExecute")
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cwctype>
#include <filesystem>
#include <mutex>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::core {

namespace {

struct FileManagerPresetSpec {
    const char* id;
    const char* displayName;
    const wchar_t* const* exeNames;
    size_t exeNameCount;
    const char* openFolderArgs;
    const char* selectFileArgs;
};

constexpr const wchar_t* kExplorerExes[] = {L"explorer.exe"};
constexpr const wchar_t* kRustyFilesExes[] = {L"rustyfiles.exe"};
constexpr const wchar_t* kArkeExes[] = {L"arke.exe"};
constexpr const wchar_t* kFilesExes[] = {L"files.exe", L"files-dev.exe"};
constexpr const wchar_t* kDopusExes[] = {L"dopusrt.exe", L"dopus.exe"};
constexpr const wchar_t* kTotalCmdExes[] = {L"totalcmd64.exe", L"totalcmd.exe"};
constexpr const wchar_t* kOneCommanderExes[] = {L"onecommander.exe"};
constexpr const wchar_t* kXyplorerExes[] = {L"xyplorer.exe"};
constexpr const wchar_t* kQDirExes[] = {L"q-dir_x64.exe", L"q-dir.exe"};
constexpr const wchar_t* kDoubleCmdExes[] = {L"doublecmd.exe"};
constexpr const wchar_t* kFreeCommanderExes[] = {L"freecommander.exe"};
constexpr const wchar_t* kMultiCommanderExes[] = {L"multicommander.exe"};
constexpr const wchar_t* kExplorerPpExes[] = {L"explorer++.exe"};
constexpr const wchar_t* kFilePilotExes[] = {L"fpilot.exe"};

constexpr std::array<FileManagerPresetSpec, 14> kPresets = {{
    {"explorer", "Windows Explorer", kExplorerExes, std::size(kExplorerExes), "\"{dir}\"", "/select,\"{path}\""},
    {"rustyfiles", "RustyFiles", kRustyFilesExes, std::size(kRustyFilesExes), "\"{dir}\"", "/select,\"{path}\""},
    {"arke", "Arke", kArkeExes, std::size(kArkeExes), "\"{dir}\"", "\"{dir}\""},
    {"files", "Files", kFilesExes, std::size(kFilesExes), "\"{dir}\"", "\"{path}\""},
    {"dopus", "Directory Opus", kDopusExes, std::size(kDopusExes), "/acmd Go \"{dir}\" NEWTAB=findexisting", "/acmd Go \"{path}\" NEWTAB=findexisting"},
    {"totalcmd", "Total Commander", kTotalCmdExes, std::size(kTotalCmdExes), "/O /T /L=\"{dir}\"", "/O /T /L=\"{path}\""},
    {"onecommander", "OneCommander", kOneCommanderExes, std::size(kOneCommanderExes), "\"{dir}\"", "\"{path}\""},
    {"xyplorer", "XYplorer", kXyplorerExes, std::size(kXyplorerExes), "\"{dir}\"", "/select=\"{path}\""},
    {"qdir", "Q-Dir", kQDirExes, std::size(kQDirExes), "/e,\"{dir}\"", "/e,/select,\"{path}\""},
    {"doublecmd", "Double Commander", kDoubleCmdExes, std::size(kDoubleCmdExes), "-C -T \"{dir}\"", "-C -T \"{path}\""},
    {"freecommander", "FreeCommander XE", kFreeCommanderExes, std::size(kFreeCommanderExes), "/C /T /L=\"{dir}\"", "/C /T /L=\"{path}\""},
    {"multicommander", "Multi Commander", kMultiCommanderExes, std::size(kMultiCommanderExes), "/T /OPEN \"{dir}\"", "/T /OPEN \"{path}\""},
    {"explorerpp", "Explorer++", kExplorerPpExes, std::size(kExplorerPpExes), "\"{dir}\"", "\"{dir}\""},
    {"filepilot", "File Pilot", kFilePilotExes, std::size(kFilePilotExes), "\"{dir}\"", "\"{dir}\""},
}};

std::wstring toLowerW(std::wstring s) {
    for (auto& ch : s) {
        ch = static_cast<wchar_t>(std::towlower(ch));
    }
    return s;
}

std::wstring trimW(std::wstring_view sv) {
    size_t start = 0;
    size_t end = sv.size();
    while (start < end && std::iswspace(sv[start])) ++start;
    while (end > start && std::iswspace(sv[end - 1])) --end;
    return std::wstring(sv.substr(start, end - start));
}

std::wstring expandEnvVarsW(const std::wstring& input) {
    if (input.find(L'%') == std::wstring::npos) {
        return input;
    }
    DWORD needed = ExpandEnvironmentStringsW(input.c_str(), nullptr, 0);
    if (needed == 0 || needed > 32768) {
        return input;
    }
    std::wstring buf(needed, L'\0');
    DWORD written = ExpandEnvironmentStringsW(input.c_str(), buf.data(), needed);
    if (written == 0) {
        return input;
    }
    if (!buf.empty() && buf.back() == L'\0') {
        buf.pop_back();
    }
    return buf;
}

std::wstring readRegistryStringValue(HKEY root, const wchar_t* subKey, const wchar_t* valueName = nullptr) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(root, subKey, 0, KEY_READ, &hKey) != ERROR_SUCCESS || !hKey) {
        return {};
    }
    DWORD type = 0;
    DWORD cb = 0;
    std::wstring out;
    if (RegQueryValueExW(hKey, valueName, nullptr, &type, nullptr, &cb) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && cb >= sizeof(wchar_t) && cb <= 65536) {
        out.resize(cb / sizeof(wchar_t));
        if (RegQueryValueExW(hKey, valueName, nullptr, &type, reinterpret_cast<LPBYTE>(out.data()), &cb) == ERROR_SUCCESS) {
            while (!out.empty() && out.back() == L'\0') {
                out.pop_back();
            }
            if (type == REG_EXPAND_SZ) {
                out = expandEnvVarsW(out);
            }
        } else {
            out.clear();
        }
    }
    RegCloseKey(hKey);
    return out;
}

std::wstring readOpenedKeyStringValue(HKEY hKey, const wchar_t* valueName) {
    DWORD type = 0;
    DWORD cb = 0;
    std::wstring out;
    if (RegQueryValueExW(hKey, valueName, nullptr, &type, nullptr, &cb) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && cb >= sizeof(wchar_t) && cb <= 65536) {
        out.resize(cb / sizeof(wchar_t));
        if (RegQueryValueExW(hKey, valueName, nullptr, &type, reinterpret_cast<LPBYTE>(out.data()), &cb) == ERROR_SUCCESS) {
            while (!out.empty() && out.back() == L'\0') {
                out.pop_back();
            }
            if (type == REG_EXPAND_SZ) {
                out = expandEnvVarsW(out);
            }
        } else {
            out.clear();
        }
    }
    return out;
}

bool fileExistsNoThrow(const std::wstring& p) {
    if (p.empty()) return false;
    const DWORD attrs = GetFileAttributesW(p.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
}

bool dirExistsNoThrow(const std::wstring& p) {
    if (p.empty()) return false;
    const DWORD attrs = GetFileAttributesW(p.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
}

std::wstring getEnvDirW(const wchar_t* name) {
    DWORD len = GetEnvironmentVariableW(name, nullptr, 0);
    if (len == 0 || len > 4096) return {};
    std::wstring buf(len, L'\0');
    DWORD written = GetEnvironmentVariableW(name, buf.data(), len);
    if (written == 0) return {};
    buf.resize(written);
    return buf;
}

bool isDriveRootPath(const std::wstring& p) noexcept {
    return p.size() == 3 && std::iswalpha(p[0]) && p[1] == L':' && p[2] == L'\\';
}

bool isUncShareRootPath(const std::wstring& p) noexcept {
    if (p.size() < 5 || p[0] != L'\\' || p[1] != L'\\') return false;
    const size_t firstSep = p.find(L'\\', 2);
    if (firstSep == std::wstring::npos || firstSep == 2 || firstSep + 1 >= p.size()) return false;
    const size_t secondSep = p.find(L'\\', firstSep + 1);
    return secondSep == std::wstring::npos;
}

const FileManagerPresetSpec* findPresetSpec(const std::string& id) noexcept {
    for (const auto& spec : kPresets) {
        if (id == spec.id) return &spec;
    }
    return nullptr;
}

std::wstring stripIconIndexSuffix(std::wstring raw) {
    raw = trimW(raw);
    if (raw.empty()) return {};
    // 兼容 "\"C:\\Path\\app.exe\",0" 或 "C:\\Path\\app.exe,-101"
    const size_t commaPos = raw.rfind(L',');
    if (commaPos != std::wstring::npos && commaPos + 1 < raw.size()) {
        bool numericSuffix = true;
        for (size_t i = commaPos + 1; i < raw.size(); ++i) {
            const wchar_t ch = raw[i];
            if (i == commaPos + 1 && ch == L'-') continue;
            if (!std::iswdigit(ch) && !std::iswspace(ch)) {
                numericSuffix = false;
                break;
            }
        }
        if (numericSuffix) {
            raw = raw.substr(0, commaPos);
        }
    }
    return FileManagerLauncher::sanitizeExecutablePath(raw);
}

std::unordered_map<std::wstring, std::wstring> buildRegistryExeIndex() {
    std::unordered_set<std::wstring> wantedExes;
    for (const auto& spec : kPresets) {
        if (std::string_view(spec.id) == "explorer") continue;
        for (size_t i = 0; i < spec.exeNameCount; ++i) {
            wantedExes.insert(spec.exeNames[i]);
        }
    }

    std::unordered_map<std::wstring, std::wstring> found;
    auto recordIfValid = [&](const std::wstring& exePath) {
        if (exePath.empty()) return;
        const std::wstring clean = FileManagerLauncher::sanitizeExecutablePath(exePath);
        if (clean.empty()) return;
        const std::wstring fnLower = toLowerW(std::filesystem::path(clean).filename().wstring());
        if (wantedExes.find(fnLower) == wantedExes.end()) return;
        if (found.find(fnLower) != found.end()) return;
        if (fileExistsNoThrow(clean)) {
            found.emplace(fnLower, clean);
        }
    };

    // 1. Windows App Paths 注册表 (HKCU -> HKLM)，支持任意自定义盘符安装
    const std::array<HKEY, 2> appPathRoots = {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    for (const auto& exeName : wantedExes) {
        if (found.find(exeName) != found.end()) continue;
        const std::wstring subKey = L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\" + exeName;
        for (HKEY root : appPathRoots) {
            const std::wstring regVal = readRegistryStringValue(root, subKey.c_str(), nullptr);
            if (!regVal.empty()) {
                recordIfValid(regVal);
                if (found.find(exeName) != found.end()) break;
            }
        }
    }

    // 2. 单趟扫描 Windows Uninstall 键 (HKCU / HKLM / WOW6432Node)，自动覆盖 Inno/NSIS/MSI/Velopack 自定义目录
    const std::array<std::pair<HKEY, const wchar_t*>, 3> uninstallRoots = {{
        {HKEY_CURRENT_USER, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"},
        {HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"},
        {HKEY_LOCAL_MACHINE, L"SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"},
    }};

    auto probeDirForWanted = [&](const std::wstring& dirRaw) {
        const std::wstring cleanDir = FileManagerLauncher::normalizeTargetPath(
            FileManagerLauncher::sanitizeExecutablePath(dirRaw));
        if (cleanDir.empty() || !dirExistsNoThrow(cleanDir)) return;
        for (const auto& exeName : wantedExes) {
            if (found.find(exeName) != found.end()) continue;
            const std::wstring direct = cleanDir + L"\\" + exeName;
            if (fileExistsNoThrow(direct)) {
                found.emplace(exeName, direct);
                continue;
            }
            const std::wstring currentSub = cleanDir + L"\\current\\" + exeName;
            if (fileExistsNoThrow(currentSub)) {
                found.emplace(exeName, currentSub);
            }
        }
    };

    for (const auto& [root, path] : uninstallRoots) {
        if (found.size() == wantedExes.size()) break;
        HKEY hUninstall = nullptr;
        if (RegOpenKeyExW(root, path, 0, KEY_READ, &hUninstall) != ERROR_SUCCESS || !hUninstall) {
            continue;
        }
        wchar_t subName[256]{};
        for (DWORD idx = 0;; ++idx) {
            DWORD subLen = static_cast<DWORD>(std::size(subName));
            const LONG enumRes = RegEnumKeyExW(hUninstall, idx, subName, &subLen, nullptr, nullptr, nullptr, nullptr);
            if (enumRes == ERROR_NO_MORE_ITEMS) break;
            if (enumRes != ERROR_SUCCESS) continue;

            HKEY hSub = nullptr;
            if (RegOpenKeyExW(hUninstall, subName, 0, KEY_READ, &hSub) != ERROR_SUCCESS || !hSub) {
                continue;
            }

            const std::wstring displayIcon = readOpenedKeyStringValue(hSub, L"DisplayIcon");
            if (!displayIcon.empty()) {
                const std::wstring iconExe = stripIconIndexSuffix(displayIcon);
                recordIfValid(iconExe);
            }

            const std::wstring installLoc = readOpenedKeyStringValue(hSub, L"InstallLocation");
            if (!installLoc.empty()) {
                probeDirForWanted(installLoc);
            } else if (!displayIcon.empty()) {
                const std::wstring iconExe = stripIconIndexSuffix(displayIcon);
                if (!iconExe.empty()) {
                    const std::filesystem::path iconParent = std::filesystem::path(iconExe).parent_path();
                    if (!iconParent.empty()) {
                        probeDirForWanted(iconParent.wstring());
                    }
                }
            }

            RegCloseKey(hSub);
            if (found.size() == wantedExes.size()) break;
        }
        RegCloseKey(hUninstall);
    }

    // 3. 系统 PATH 环境变量兜底 (SearchPathW)
    for (const auto& exeName : wantedExes) {
        if (found.find(exeName) != found.end()) continue;
        wchar_t pathBuf[MAX_PATH * 2]{};
        const DWORD len = SearchPathW(nullptr, exeName.c_str(), nullptr, static_cast<DWORD>(std::size(pathBuf)), pathBuf, nullptr);
        if (len > 0 && len < std::size(pathBuf)) {
            recordIfValid(std::wstring(pathBuf, len));
        }
    }

    return found;
}

std::wstring probePresetExeOnDisk(
    const std::string& presetId,
    const std::unordered_map<std::wstring, std::wstring>* registryIndex = nullptr) {
    if (registryIndex) {
        if (const auto* spec = findPresetSpec(presetId)) {
            for (size_t i = 0; i < spec->exeNameCount; ++i) {
                auto it = registryIndex->find(spec->exeNames[i]);
                if (it != registryIndex->end() && fileExistsNoThrow(it->second)) {
                    return it->second;
                }
            }
        }
    }

    const std::wstring localApp = getEnvDirW(L"LOCALAPPDATA");
    const std::wstring progFiles = getEnvDirW(L"ProgramFiles");
    const std::wstring progFiles86 = getEnvDirW(L"ProgramFiles(x86)");
    const std::wstring userProfile = getEnvDirW(L"USERPROFILE");

    std::vector<std::wstring> candidates;
    auto pushIf = [&](const std::wstring& base, const wchar_t* rel) {
        if (!base.empty()) {
            candidates.push_back(base + L"\\" + rel);
        }
    };

    if (presetId == "explorer") {
        const std::wstring winDir = getEnvDirW(L"WINDIR");
        if (!winDir.empty()) candidates.push_back(winDir + L"\\explorer.exe");
        candidates.push_back(L"C:\\Windows\\explorer.exe");
    } else if (presetId == "rustyfiles") {
        pushIf(localApp, L"rustyfiles\\current\\rustyfiles.exe");
        pushIf(localApp, L"rustyfiles\\rustyfiles.exe");
        pushIf(localApp, L"Programs\\rustyfiles\\rustyfiles.exe");
        pushIf(localApp, L"Programs\\RustyFiles\\rustyfiles.exe");
        pushIf(progFiles, L"rustyfiles\\rustyfiles.exe");
        pushIf(progFiles, L"RustyFiles\\rustyfiles.exe");
        pushIf(localApp, L"Microsoft\\WinGet\\Links\\rustyfiles.exe");
        pushIf(userProfile, L"scoop\\apps\\rustyfiles\\current\\rustyfiles.exe");
        pushIf(userProfile, L"scoop\\shims\\rustyfiles.exe");
    } else if (presetId == "arke") {
        pushIf(localApp, L"Programs\\Arke\\Arke.exe");
        pushIf(localApp, L"Arke\\Arke.exe");
        pushIf(progFiles, L"Arke\\Arke.exe");
        pushIf(userProfile, L"scoop\\apps\\arke\\current\\Arke.exe");
    } else if (presetId == "files") {
        pushIf(localApp, L"Microsoft\\WindowsApps\\files-dev.exe");
        pushIf(localApp, L"Microsoft\\WindowsApps\\Files.exe");
        pushIf(progFiles, L"Files\\Files.exe");
    } else if (presetId == "dopus") {
        pushIf(progFiles, L"GPSoftware\\Directory Opus\\dopusrt.exe");
        pushIf(progFiles, L"GPSoftware\\Directory Opus\\dopus.exe");
        pushIf(progFiles86, L"GPSoftware\\Directory Opus\\dopusrt.exe");
    } else if (presetId == "totalcmd") {
        candidates.push_back(L"C:\\totalcmd\\TOTALCMD64.EXE");
        candidates.push_back(L"C:\\totalcmd\\TOTALCMD.EXE");
        pushIf(progFiles, L"totalcmd\\TOTALCMD64.EXE");
        pushIf(progFiles, L"Total Commander\\TOTALCMD64.EXE");
        pushIf(progFiles86, L"totalcmd\\TOTALCMD.EXE");
        pushIf(userProfile, L"scoop\\apps\\totalcommander\\current\\TOTALCMD64.EXE");
    } else if (presetId == "onecommander") {
        pushIf(localApp, L"OneCommander\\OneCommander.exe");
        pushIf(progFiles, L"OneCommander\\OneCommander.exe");
        pushIf(localApp, L"Microsoft\\WindowsApps\\OneCommander.exe");
        pushIf(userProfile, L"scoop\\apps\\onecommander\\current\\OneCommander.exe");
    } else if (presetId == "xyplorer") {
        pushIf(progFiles86, L"XYplorer\\XYplorer.exe");
        pushIf(progFiles, L"XYplorer\\XYplorer.exe");
        pushIf(localApp, L"XYplorer\\XYplorer.exe");
        pushIf(userProfile, L"scoop\\apps\\xyplorer\\current\\XYplorer.exe");
    } else if (presetId == "qdir") {
        pushIf(progFiles, L"Q-Dir\\Q-Dir_x64.exe");
        pushIf(progFiles, L"Q-Dir\\Q-Dir.exe");
        pushIf(progFiles86, L"Q-Dir\\Q-Dir.exe");
    } else if (presetId == "doublecmd") {
        pushIf(progFiles, L"Double Commander\\doublecmd.exe");
        pushIf(progFiles86, L"Double Commander\\doublecmd.exe");
        pushIf(userProfile, L"scoop\\apps\\doublecmd\\current\\doublecmd.exe");
    } else if (presetId == "freecommander") {
        pushIf(progFiles, L"FreeCommander XE\\FreeCommander.exe");
        pushIf(progFiles86, L"FreeCommander XE\\FreeCommander.exe");
        pushIf(localApp, L"FreeCommander XE\\FreeCommander.exe");
        pushIf(userProfile, L"scoop\\apps\\freecommander\\current\\FreeCommander.exe");
    } else if (presetId == "multicommander") {
        pushIf(progFiles, L"MultiCommander (x64)\\MultiCommander.exe");
        pushIf(progFiles, L"MultiCommander\\MultiCommander.exe");
        pushIf(progFiles86, L"MultiCommander\\MultiCommander.exe");
        pushIf(userProfile, L"scoop\\apps\\multicommander\\current\\MultiCommander.exe");
    } else if (presetId == "explorerpp") {
        pushIf(progFiles, L"Explorer++\\Explorer++.exe");
        pushIf(progFiles86, L"Explorer++\\Explorer++.exe");
        pushIf(localApp, L"Explorer++\\Explorer++.exe");
        pushIf(userProfile, L"scoop\\apps\\explorerplusplus\\current\\Explorer++.exe");
    } else if (presetId == "filepilot") {
        pushIf(localApp, L"Voidstar\\FilePilot\\FPilot.exe");
        pushIf(localApp, L"Programs\\FilePilot\\FPilot.exe");
        pushIf(progFiles, L"File Pilot\\FPilot.exe");
        pushIf(progFiles, L"FilePilot\\FPilot.exe");
    }

    for (const auto& c : candidates) {
        if (fileExistsNoThrow(c)) {
            return c;
        }
    }
    return {};
}

std::wstring resolveWatchProcessNameForExe(const std::wstring& exePath, const std::string& presetId) {
    if (presetId == "dopus") {
        return L"dopus.exe";
    }
    if (!exePath.empty()) {
        std::filesystem::path p(exePath);
        const std::wstring fn = toLowerW(p.filename().wstring());
        if (!fn.empty()) return fn;
    }
    return L"explorer.exe";
}

bool tryLaunchViaDesktopMediumIl(const std::wstring& exePath, const std::wstring& args) noexcept {
    // RAII COM STA 守卫声明在全部 ComPtr 之前，确保 shellWindows 等接口严格先于 CoUninitialize() 释放
    struct ScopedComSta {
        HRESULT hr = E_FAIL;
        ScopedComSta() noexcept : hr(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED)) {}
        ~ScopedComSta() noexcept {
            if (SUCCEEDED(hr)) {
                CoUninitialize();
            }
        }
    } const comGuard;
    bool launched = false;

    Microsoft::WRL::ComPtr<IShellWindows> shellWindows;
    if (SUCCEEDED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_LOCAL_SERVER,
                                   IID_PPV_ARGS(&shellWindows))) && shellWindows) {
        VARIANT vEmpty{};
        VariantInit(&vEmpty);
        long hwndDesktop = 0;
        Microsoft::WRL::ComPtr<IDispatch> dispDesktop;
        if (SUCCEEDED(shellWindows->FindWindowSW(&vEmpty, &vEmpty, SWC_DESKTOP, &hwndDesktop,
                                                 SWFO_NEEDDISPATCH, &dispDesktop)) && dispDesktop) {
            Microsoft::WRL::ComPtr<IServiceProvider> sp;
            if (SUCCEEDED(dispDesktop.As(&sp)) && sp) {
                Microsoft::WRL::ComPtr<IShellBrowser> browser;
                if (SUCCEEDED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&browser))) && browser) {
                    Microsoft::WRL::ComPtr<IShellView> view;
                    if (SUCCEEDED(browser->QueryActiveShellView(&view)) && view) {
                        Microsoft::WRL::ComPtr<IDispatch> dispView;
                        if (SUCCEEDED(view->GetItemObject(SVGIO_BACKGROUND, IID_PPV_ARGS(&dispView))) && dispView) {
                            Microsoft::WRL::ComPtr<IShellFolderViewDual> folderView;
                            if (SUCCEEDED(dispView.As(&folderView)) && folderView) {
                                Microsoft::WRL::ComPtr<IDispatch> dispApp;
                                if (SUCCEEDED(folderView->get_Application(&dispApp)) && dispApp) {
                                    Microsoft::WRL::ComPtr<IShellDispatch2> shellDisp;
                                    if (SUCCEEDED(dispApp.As(&shellDisp)) && shellDisp) {
                                        BSTR bFile = SysAllocString(exePath.c_str());
                                        VARIANT vArgs{}, vDir{}, vVerb{}, vShow{};
                                        VariantInit(&vArgs);
                                        VariantInit(&vDir);
                                        VariantInit(&vVerb);
                                        VariantInit(&vShow);
                                        if (!args.empty()) {
                                            vArgs.vt = VT_BSTR;
                                            vArgs.bstrVal = SysAllocString(args.c_str());
                                        }
                                        vVerb.vt = VT_BSTR;
                                        vVerb.bstrVal = SysAllocString(L"open");
                                        vShow.vt = VT_I4;
                                        vShow.lVal = SW_SHOWNORMAL;

                                        // 隔离 <shellapi.h> 的 #define ShellExecute ShellExecuteW 宏，避免在 Windows SDK 10.0.26100+ 破坏 COM 方法名
#pragma push_macro("ShellExecute")
#undef ShellExecute
                                        if (bFile && SUCCEEDED(shellDisp->ShellExecute(bFile, vArgs, vDir, vVerb, vShow))) {
                                            launched = true;
                                        }
#pragma pop_macro("ShellExecute")
                                        if (bFile) SysFreeString(bFile);
                                        VariantClear(&vArgs);
                                        VariantClear(&vDir);
                                        VariantClear(&vVerb);
                                        VariantClear(&vShow);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    return launched;
}

bool launchSilentDirect(const std::wstring& exePath, const std::wstring& args) noexcept {
    const std::wstring cleanExe = FileManagerLauncher::sanitizeExecutablePath(exePath);
    if (cleanExe.empty()) return false;

    const std::wstring fnLower = toLowerW(std::filesystem::path(cleanExe).filename().wstring());
    const bool isBareExplorer = (fnLower == L"explorer.exe" &&
                                 cleanExe.find(L'\\') == std::wstring::npos &&
                                 cleanExe.find(L'/') == std::wstring::npos);
    if (!isBareExplorer && !fileExistsNoThrow(cleanExe)) {
        LOG_WARN("[FileManager] Configured executable does not exist on disk: exe={}",
                 WinUtils::wstringToUtf8(cleanExe));
        return false;
    }

    // 提权环境下优先通过桌面 Explorer Medium IL 降权启动第三方管理器（防止继承管理员令牌异常或无法拖放）
    if (WinUtils::isCurrentProcessElevated()) {
        if (tryLaunchViaDesktopMediumIl(cleanExe, args)) {
            return true;
        }
    }

    // 严格使用 SEE_MASK_FLAG_NO_UI：彻底消灭「没有注册类」等原生模态错误对话框
    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    sei.lpVerb = L"open";
    sei.lpFile = cleanExe.c_str();
    sei.lpParameters = args.empty() ? nullptr : args.c_str();
    sei.nShow = SW_SHOWNORMAL;
    if (ShellExecuteExW(&sei)) {
        return true;
    }

    // 二次兜底：直接 CreateProcessW（彻底绕开全部 Shell 动词与 COM 注册表）
    std::wstring cmdLine = L"\"" + cleanExe + L"\"";
    if (!args.empty()) {
        cmdLine += L" ";
        cmdLine += args;
    }
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_SHOWNORMAL;
    PROCESS_INFORMATION pi{};
    if (CreateProcessW(cleanExe.c_str(), cmdLine.data(), nullptr, nullptr, FALSE,
                       CREATE_UNICODE_ENVIRONMENT, nullptr, nullptr, &si, &pi)) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return true;
    }
    return false;
}

constexpr auto kDetectedManagersCacheTtl = std::chrono::seconds(60);

struct DetectedManagersCacheState {
    std::mutex mutex;
    std::chrono::steady_clock::time_point updatedAt{};
    bool valid = false;
    std::wstring sysDefaultExe;
    std::vector<DetectedFileManager> managers;
};

DetectedManagersCacheState& detectedManagersCache() {
    static DetectedManagersCacheState s_cache;
    return s_cache;
}

void invalidateDetectedManagersCache() {
    auto& cache = detectedManagersCache();
    std::lock_guard lock(cache.mutex);
    cache.valid = false;
}

std::vector<DetectedFileManager> detectInstalledManagersCached(std::wstring* outSysDefaultExe, bool forceRefresh = false) {
    const auto now = std::chrono::steady_clock::now();
    if (!forceRefresh) {
        auto& cache = detectedManagersCache();
        std::lock_guard lock(cache.mutex);
        if (cache.valid && (now - cache.updatedAt) < kDetectedManagersCacheTtl) {
            if (outSysDefaultExe) {
                *outSysDefaultExe = cache.sysDefaultExe;
            }
            return cache.managers;
        }
    }

    const std::wstring sysDefaultExe = FileManagerLauncher::detectSystemDefaultExePath();
    const std::string sysDefaultPreset = FileManagerLauncher::matchPresetIdByExePath(sysDefaultExe);
    const auto registryIndex = buildRegistryExeIndex();

    std::vector<DetectedFileManager> result;
    result.reserve(kPresets.size() + 1);

    for (const auto& spec : kPresets) {
        DetectedFileManager item;
        item.id = spec.id;
        item.name = spec.displayName;
        item.openFolderArgs = spec.openFolderArgs;
        item.selectFileArgs = spec.selectFileArgs;

        std::wstring foundExe;
        if (!sysDefaultExe.empty() && sysDefaultPreset == spec.id && fileExistsNoThrow(sysDefaultExe)) {
            foundExe = sysDefaultExe;
            item.isSystemDefault = true;
        } else {
            foundExe = probePresetExeOnDisk(spec.id, &registryIndex);
            if (std::string_view(spec.id) == "explorer" && sysDefaultExe.empty()) {
                item.isSystemDefault = true;
            }
        }
        item.installed = !foundExe.empty();
        item.exePath = WinUtils::wstringToUtf8(foundExe);
        result.push_back(std::move(item));
    }

    // 若系统默认是一个不在预设清单中的小众第三方管理器，也如实探测并暴露给 UI
    if (!sysDefaultExe.empty() && sysDefaultPreset.empty() && fileExistsNoThrow(sysDefaultExe)) {
        DetectedFileManager customSys;
        customSys.id = "system_third_party";
        customSys.name = WinUtils::wstringToUtf8(std::filesystem::path(sysDefaultExe).stem().wstring());
        customSys.exePath = WinUtils::wstringToUtf8(sysDefaultExe);
        customSys.openFolderArgs = "\"{dir}\"";
        customSys.selectFileArgs = "\"{dir}\"";
        customSys.installed = true;
        customSys.isSystemDefault = true;
        result.push_back(std::move(customSys));
    }

    {
        auto& cache = detectedManagersCache();
        std::lock_guard lock(cache.mutex);
        cache.sysDefaultExe = sysDefaultExe;
        cache.managers = result;
        cache.updatedAt = std::chrono::steady_clock::now();
        cache.valid = true;
    }

    if (outSysDefaultExe) {
        *outSysDefaultExe = sysDefaultExe;
    }
    return result;
}

}  // namespace

FileManagerConfig FileManagerLauncher::loadConfig() {
    auto& cfg = ConfigManager::instance();
    FileManagerConfig out;
    out.mode = cfg.get<std::string>("/general/fileManager/mode", "auto");
    if (out.mode != "auto" && out.mode != "preset" && out.mode != "custom") {
        out.mode = "auto";
    }
    out.presetId = cfg.get<std::string>("/general/fileManager/presetId", "explorer");
    out.customExePath = cfg.get<std::string>("/general/fileManager/customExePath", "");
    out.customOpenFolderArgs = cfg.get<std::string>("/general/fileManager/customOpenFolderArgs", "\"{dir}\"");
    out.customSelectFileArgs = cfg.get<std::string>("/general/fileManager/customSelectFileArgs", "\"{path}\"");
    return out;
}

bool FileManagerLauncher::saveConfig(const FileManagerConfig& cfg) {
    std::string mode = cfg.mode;
    if (mode != "auto" && mode != "preset" && mode != "custom") {
        mode = "auto";
    }
    const std::string sanitizedExe = WinUtils::wstringToUtf8(
        sanitizeExecutablePath(WinUtils::utf8ToWstring(cfg.customExePath)));
    return ConfigManager::instance().mergePatch({
        {"general", {
            {"fileManager", {
                {"mode", mode},
                {"presetId", cfg.presetId},
                {"customExePath", sanitizedExe},
                {"customOpenFolderArgs", cfg.customOpenFolderArgs.empty() ? "\"{dir}\"" : cfg.customOpenFolderArgs},
                {"customSelectFileArgs", cfg.customSelectFileArgs.empty() ? "\"{path}\"" : cfg.customSelectFileArgs},
            }},
        }},
    }, "/general/fileManager");
}

std::wstring FileManagerLauncher::sanitizeExecutablePath(const std::wstring& rawPath) {
    std::wstring s = trimW(rawPath);
    while (s.size() >= 2 &&
           ((s.front() == L'"' && s.back() == L'"') || (s.front() == L'\'' && s.back() == L'\''))) {
        s = trimW(s.substr(1, s.size() - 2));
    }
    s = trimW(expandEnvVarsW(s));
    while (s.size() >= 2 &&
           ((s.front() == L'"' && s.back() == L'"') || (s.front() == L'\'' && s.back() == L'\''))) {
        s = trimW(s.substr(1, s.size() - 2));
    }
    return s;
}

std::wstring FileManagerLauncher::normalizeTargetPath(const std::wstring& rawPath) {
    std::wstring s = trimW(rawPath);
    while (s.size() >= 2 && s.front() == L'"' && s.back() == L'"') {
        s = trimW(s.substr(1, s.size() - 2));
    }
    if (s.empty()) return s;

    // 统一分隔符为反斜杠，保留 UNC 前缀 \\server\share 与盘符根 E:\ 语义
    for (auto& ch : s) {
        if (ch == L'/') ch = L'\\';
    }

    // 盘符仅写 "E:" 时补全为 "E:\"
    if (s.size() == 2 && std::iswalpha(s[0]) && s[1] == L':') {
        s.push_back(L'\\');
        return s;
    }

    // 剥除非盘符根的尾部多余反斜杠，防止 std::filesystem::path::parent_path() 误返回自身
    while (s.size() > 3 && s.back() == L'\\') {
        if (isDriveRootPath(s)) break;
        s.pop_back();
    }
    return s;
}

std::wstring FileManagerLauncher::extractExecutableFromCommandString(const std::wstring& rawCommand) {
    const std::wstring trimmed = trimW(expandEnvVarsW(rawCommand));
    if (trimmed.empty()) return {};

    std::wstring candidate;
    if (trimmed.front() == L'"') {
        const size_t closeQuote = trimmed.find(L'"', 1);
        if (closeQuote != std::wstring::npos && closeQuote > 1) {
            candidate = trimmed.substr(1, closeQuote - 1);
        }
    } else {
        // 先寻找 .exe（兼容路径含空格却未加引号的历史注册表写法）
        const std::wstring lower = toLowerW(trimmed);
        const size_t exePos = lower.find(L".exe");
        if (exePos != std::wstring::npos) {
            candidate = trimmed.substr(0, exePos + 4);
        } else {
            const size_t spacePos = trimmed.find_first_of(L" \t");
            candidate = (spacePos == std::wstring::npos) ? trimmed : trimmed.substr(0, spacePos);
        }
    }

    candidate = trimW(candidate);
    if (candidate.empty()) return {};

    // 跳过系统命令包装器如 rundll32 / cmd / powershell
    const std::wstring fnLower = toLowerW(std::filesystem::path(candidate).filename().wstring());
    if (fnLower == L"rundll32.exe" || fnLower == L"cmd.exe" || fnLower == L"powershell.exe") {
        return {};
    }
    return candidate;
}

std::string FileManagerLauncher::matchPresetIdByExePath(const std::wstring& exePath) {
    const std::wstring clean = sanitizeExecutablePath(exePath);
    if (clean.empty()) return {};
    const std::wstring fnLower = toLowerW(std::filesystem::path(clean).filename().wstring());
    for (const auto& spec : kPresets) {
        for (size_t i = 0; i < spec.exeNameCount; ++i) {
            if (fnLower == spec.exeNames[i]) {
                return spec.id;
            }
        }
    }
    return {};
}

std::wstring FileManagerLauncher::detectSystemDefaultExePath() {
    // 按 Windows Shell 解析优先级逐级查 HKCU -> HKCR，同时尊重自定义默认 verb（如 RustyFiles / Arke / DOpus / Files）
    auto resolveShellRoot = [](HKEY root, const wchar_t* classPath) -> std::wstring {
        const std::wstring shellBase = std::wstring(classPath) + L"\\shell";
        std::wstring defaultVerb = trimW(readRegistryStringValue(root, shellBase.c_str(), nullptr));
        std::vector<std::wstring> verbsToTry;
        if (!defaultVerb.empty() && toLowerW(defaultVerb) != L"none") {
            verbsToTry.push_back(defaultVerb);
        }
        verbsToTry.push_back(L"open");

        for (const auto& verb : verbsToTry) {
            const std::wstring cmdKey = shellBase + L"\\" + verb + L"\\command";
            const std::wstring rawCmd = readRegistryStringValue(root, cmdKey.c_str(), nullptr);
            if (!rawCmd.empty()) {
                const std::wstring exe = extractExecutableFromCommandString(rawCmd);
                if (!exe.empty()) {
                    const std::wstring fnLower = toLowerW(std::filesystem::path(exe).filename().wstring());
                    if (fnLower != L"explorer.exe" && fileExistsNoThrow(exe)) {
                        return exe;
                    }
                    if (fnLower == L"explorer.exe") {
                        return exe;
                    }
                }
            }
        }
        return {};
    };

    // 优先检查当前用户 (HKCU) 覆写：RustyFiles / Arke / Files / OneCommander / DOpus 默认均写入此处
    if (auto p = resolveShellRoot(HKEY_CURRENT_USER, L"Software\\Classes\\Folder"); !p.empty()) {
        if (toLowerW(std::filesystem::path(p).filename().wstring()) != L"explorer.exe") return p;
    }
    if (auto p = resolveShellRoot(HKEY_CURRENT_USER, L"Software\\Classes\\Directory"); !p.empty()) {
        if (toLowerW(std::filesystem::path(p).filename().wstring()) != L"explorer.exe") return p;
    }
    if (auto p = resolveShellRoot(HKEY_CLASSES_ROOT, L"Folder"); !p.empty()) {
        if (toLowerW(std::filesystem::path(p).filename().wstring()) != L"explorer.exe") return p;
    }
    if (auto p = resolveShellRoot(HKEY_CLASSES_ROOT, L"Directory"); !p.empty()) {
        if (toLowerW(std::filesystem::path(p).filename().wstring()) != L"explorer.exe") return p;
    }
    return {};
}

std::vector<DetectedFileManager> FileManagerLauncher::detectInstalledManagers(bool forceRefresh) {
    return detectInstalledManagersCached(nullptr, forceRefresh);
}

std::wstring FileManagerLauncher::expandCommandTemplate(
    const std::wstring& tmpl,
    const std::wstring& targetPath,
    const std::wstring& dirPath,
    const std::wstring& fileName) {
    std::wstring out = tmpl.empty() ? std::wstring(L"\"{path}\"") : tmpl;
    auto replaceAll = [&](const std::wstring& token, const std::wstring& value) {
        size_t pos = 0;
        while ((pos = out.find(token, pos)) != std::wstring::npos) {
            out.replace(pos, token.size(), value);
            pos += value.size();
        }
    };
    replaceAll(L"{path}", targetPath);
    replaceAll(L"{dir}", dirPath);
    replaceAll(L"{name}", fileName);
    replaceAll(L"%1", targetPath);
    return out;
}

EffectiveFileManagerInfo FileManagerLauncher::evaluateEffectiveManager(
    const FileManagerConfig& cfg,
    const std::wstring& systemDefaultExePath,
    const std::vector<DetectedFileManager>& detectedManagers,
    bool verifyCustomExeOnDisk) {
    EffectiveFileManagerInfo info{};
    info.configuredMode = (cfg.mode == "preset" || cfg.mode == "custom") ? cfg.mode : "auto";

    // 1. Custom 模式评估
    if (info.configuredMode == "custom") {
        const std::wstring cleanExe = sanitizeExecutablePath(WinUtils::utf8ToWstring(cfg.customExePath));
        if (cleanExe.empty()) {
            info.valid = false;
            info.fallbackToExplorer = true;
            info.fallbackReason = "custom_exe_empty";
            return info;
        }
        const std::wstring fnLower = toLowerW(std::filesystem::path(cleanExe).filename().wstring());
        if (fnLower == L"explorer.exe") {
            info.resolvedId = "explorer";
            info.displayName = "Windows Explorer";
            info.exePath = WinUtils::wstringToUtf8(cleanExe);
            info.valid = true;
            return info;
        }
        if (verifyCustomExeOnDisk && !fileExistsNoThrow(cleanExe)) {
            info.resolvedId = "explorer";
            info.displayName = "Windows Explorer";
            info.exePath = WinUtils::wstringToUtf8(cleanExe);
            info.valid = false;
            info.fallbackToExplorer = true;
            info.fallbackReason = "custom_exe_not_found";
            return info;
        }

        const std::string matchedPreset = matchPresetIdByExePath(cleanExe);
        info.resolvedId = "custom";
        if (const auto* spec = findPresetSpec(matchedPreset)) {
            info.displayName = spec->displayName;
        } else {
            const std::wstring stem = std::filesystem::path(cleanExe).stem().wstring();
            info.displayName = stem.empty() ? WinUtils::wstringToUtf8(cleanExe) : WinUtils::wstringToUtf8(stem);
        }
        info.exePath = WinUtils::wstringToUtf8(cleanExe);
        info.valid = true;
        return info;
    }

    // 2. Preset 模式评估
    if (info.configuredMode == "preset") {
        if (cfg.presetId.empty() || cfg.presetId == "explorer") {
            info.resolvedId = "explorer";
            info.displayName = "Windows Explorer";
            info.valid = true;
            return info;
        }
        for (const auto& det : detectedManagers) {
            if (det.id == cfg.presetId && det.installed && !det.exePath.empty()) {
                info.resolvedId = det.id;
                info.displayName = det.name;
                info.exePath = det.exePath;
                info.valid = true;
                return info;
            }
        }
        info.resolvedId = "explorer";
        info.displayName = "Windows Explorer";
        info.valid = false;
        info.fallbackToExplorer = true;
        info.fallbackReason = "preset_not_installed";
        return info;
    }

    // 3. Auto 模式评估
    const std::wstring cleanSysDef = sanitizeExecutablePath(systemDefaultExePath);
    if (!cleanSysDef.empty()) {
        const std::wstring sysFnLower = toLowerW(std::filesystem::path(cleanSysDef).filename().wstring());
        if (sysFnLower != L"explorer.exe") {
            const std::string matchedId = matchPresetIdByExePath(cleanSysDef);
            if (const auto* spec = findPresetSpec(matchedId)) {
                info.resolvedId = spec->id;
                info.displayName = spec->displayName;
            } else {
                info.resolvedId = "system_third_party";
                const std::wstring stem = std::filesystem::path(cleanSysDef).stem().wstring();
                info.displayName = stem.empty() ? WinUtils::wstringToUtf8(cleanSysDef) : WinUtils::wstringToUtf8(stem);
            }
            info.exePath = WinUtils::wstringToUtf8(cleanSysDef);
            info.valid = true;
            return info;
        }
    }

    info.resolvedId = "explorer";
    info.displayName = "Windows Explorer";
    info.valid = true;
    return info;
}

FileManagerLaunchPlan FileManagerLauncher::resolveLaunchPlan(
    const std::wstring& targetPath,
    bool isDirectory,
    const FileManagerConfig& cfg,
    const std::wstring& systemDefaultExePath,
    const std::vector<DetectedFileManager>& detectedManagers,
    FileManagerAction action) {
    FileManagerLaunchPlan plan{};
    const std::wstring cleanTarget = normalizeTargetPath(targetPath);
    const std::filesystem::path fsTarget(cleanTarget);

    const bool isRootDir = isDriveRootPath(cleanTarget) || isUncShareRootPath(cleanTarget);
    const std::filesystem::path parentPath = (!isRootDir && fsTarget.has_parent_path())
        ? fsTarget.parent_path()
        : std::filesystem::path{};
    const bool hasDistinctParent = !parentPath.empty() && parentPath != fsTarget;

    bool shouldRevealInParent = false;
    switch (action) {
        case FileManagerAction::OpenDirectory:
            shouldRevealInParent = false;
            break;
        case FileManagerAction::RevealItem:
            shouldRevealInParent = !isDirectory || hasDistinctParent;
            break;
        case FileManagerAction::OpenOrSelectAuto:
        default:
            shouldRevealInParent = !isDirectory;
            break;
    }

    const std::wstring dirPath = shouldRevealInParent
        ? (hasDistinctParent ? parentPath.wstring() : cleanTarget)
        : cleanTarget;
    const std::wstring fileName = fsTarget.filename().wstring();

    auto makeCustomOrPresetPlan = [&](const std::string& id,
                                      const std::wstring& exe,
                                      const std::wstring& openTmpl,
                                      const std::wstring& selectTmpl) -> FileManagerLaunchPlan {
        FileManagerLaunchPlan p{};
        p.useNativeShellSelect = false;
        p.revealInParent = shouldRevealInParent;
        p.exePath = exe;
        p.args = expandCommandTemplate(shouldRevealInParent ? selectTmpl : openTmpl, cleanTarget, dirPath, fileName);
        p.watchProcessName = resolveWatchProcessNameForExe(exe, id);
        p.expectCabinetFolder = false;
        p.resolvedId = id;
        return p;
    };

    // 1. Custom 极客自定义模板模式（支持自动去引号、环境变量展开）
    if (cfg.mode == "custom" && !cfg.customExePath.empty()) {
        const std::wstring customExe = sanitizeExecutablePath(WinUtils::utf8ToWstring(cfg.customExePath));
        if (!customExe.empty() &&
            toLowerW(std::filesystem::path(customExe).filename().wstring()) != L"explorer.exe") {
            return makeCustomOrPresetPlan(
                "custom",
                customExe,
                WinUtils::utf8ToWstring(cfg.customOpenFolderArgs),
                WinUtils::utf8ToWstring(cfg.customSelectFileArgs));
        }
    }

    // 2. Preset 显式指定第三方管理器（无需篡改系统注册表）
    if (cfg.mode == "preset" && !cfg.presetId.empty() && cfg.presetId != "explorer") {
        for (const auto& det : detectedManagers) {
            if (det.id == cfg.presetId && det.installed && !det.exePath.empty()) {
                return makeCustomOrPresetPlan(
                    det.id,
                    sanitizeExecutablePath(WinUtils::utf8ToWstring(det.exePath)),
                    WinUtils::utf8ToWstring(det.openFolderArgs),
                    WinUtils::utf8ToWstring(det.selectFileArgs));
            }
        }
        if (const auto* spec = findPresetSpec(cfg.presetId)) {
            const std::wstring probed = probePresetExeOnDisk(cfg.presetId);
            if (!probed.empty()) {
                return makeCustomOrPresetPlan(
                    spec->id,
                    probed,
                    WinUtils::utf8ToWstring(spec->openFolderArgs),
                    WinUtils::utf8ToWstring(spec->selectFileArgs));
            }
        }
    }

    // 3. Auto 模式：若系统默认资源管理器已是第三方（例如 RustyFiles / Arke / Files / DOpus / OneCommander），
    //    绕开有风险的 DelegateExecute COM 类，直接按预设 CLI 精准拉起，彻底消灭「没有注册类」弹窗！
    if (cfg.mode == "auto" && !systemDefaultExePath.empty()) {
        const std::wstring cleanSysDef = sanitizeExecutablePath(systemDefaultExePath);
        const std::wstring sysFnLower = toLowerW(std::filesystem::path(cleanSysDef).filename().wstring());
        if (!cleanSysDef.empty() && sysFnLower != L"explorer.exe") {
            const std::string matchedId = matchPresetIdByExePath(cleanSysDef);
            if (const auto* spec = findPresetSpec(matchedId)) {
                return makeCustomOrPresetPlan(
                    spec->id,
                    cleanSysDef,
                    WinUtils::utf8ToWstring(spec->openFolderArgs),
                    WinUtils::utf8ToWstring(spec->selectFileArgs));
            }
            return makeCustomOrPresetPlan(
                "system_third_party",
                cleanSysDef,
                L"\"{dir}\"",
                L"\"{dir}\"");
        }
    }

    // 4. 原生 Windows 资源管理器（SHOpenFolderAndSelectItems + 静默 explorer.exe /select 兜底）
    plan.useNativeShellSelect = true;
    plan.revealInParent = shouldRevealInParent;
    plan.watchProcessName = L"explorer.exe";
    plan.expectCabinetFolder = true;
    plan.resolvedId = "explorer";
    return plan;
}

bool FileManagerLauncher::executePlanSilently(const FileManagerLaunchPlan& plan) {
    if (plan.useNativeShellSelect || plan.exePath.empty()) {
        return false;
    }
    const bool ok = launchSilentDirect(plan.exePath, plan.args);
    if (ok) {
        if (plan.resolvedId != "explorer") {
            StatsManager::instance().recordFeatureUsage("use_fm_3p");
        }
        LOG_INFO("[FileManager] Launched third-party file manager: id={}, exe={}, args={}",
                 plan.resolvedId, WinUtils::wstringToUtf8(plan.exePath), WinUtils::wstringToUtf8(plan.args));
    } else {
        LOG_WARN("[FileManager] Failed to launch third-party file manager silently: id={}, exe={}",
                 plan.resolvedId, WinUtils::wstringToUtf8(plan.exePath));
    }
    return ok;
}

FileManagerTestResult FileManagerLauncher::testConfiguredManager(const std::wstring& testDirPath) {
    FileManagerTestResult result{};
    const std::wstring cleanDir = normalizeTargetPath(testDirPath);
    result.path = WinUtils::wstringToUtf8(cleanDir);

    const auto cfg = loadConfig();
    std::wstring sysDef;
    const auto detected = detectInstalledManagersCached(&sysDef, false);
    const auto effective = evaluateEffectiveManager(cfg, sysDef, detected, /*verifyCustomExeOnDisk=*/true);

    result.resolvedId = effective.resolvedId;
    result.displayName = effective.displayName;
    result.exePath = effective.exePath;

    // 严格诊断：测试模式绝不掩盖失效配置去静默弹一个 Windows Explorer 冒充测试成功
    if (!effective.valid) {
        result.success = false;
        if (effective.fallbackReason == "custom_exe_empty") {
            result.errorCode = "CUSTOM_EXE_EMPTY";
        } else if (effective.fallbackReason == "custom_exe_not_found") {
            result.errorCode = "CUSTOM_EXE_NOT_FOUND";
        } else if (effective.fallbackReason == "preset_not_installed") {
            result.errorCode = "PRESET_NOT_INSTALLED";
        } else {
            result.errorCode = "LAUNCH_FAILED";
        }
        LOG_WARN("[FileManager] Test open aborted due to invalid configuration: mode={}, reason={}, exe={}",
                 cfg.mode, effective.fallbackReason, effective.exePath);
        return result;
    }

    const auto plan = resolveLaunchPlan(
        cleanDir, /*isDirectory=*/true, cfg, sysDef, detected, FileManagerAction::OpenDirectory);
    result.resolvedId = plan.resolvedId;
    result.args = WinUtils::wstringToUtf8(plan.args);

    if (!plan.useNativeShellSelect) {
        result.exePath = WinUtils::wstringToUtf8(plan.exePath);
        const bool ok = executePlanSilently(plan);
        result.success = ok;
        if (!ok) {
            result.errorCode = "LAUNCH_FAILED";
        }
        return result;
    }

    const bool ok = WinUtils::openDirectory(cleanDir);
    result.success = ok;
    if (!ok) {
        result.errorCode = "LAUNCH_FAILED";
    }
    return result;
}

nlohmann::json FileManagerLauncher::getConfigAndDetectedJson(bool forceRefresh) {
    const auto cfg = loadConfig();
    std::wstring sysDef;
    const auto detected = detectInstalledManagersCached(&sysDef, forceRefresh);
    const std::string sysDefPreset = matchPresetIdByExePath(sysDef);
    const auto effective = evaluateEffectiveManager(cfg, sysDef, detected, /*verifyCustomExeOnDisk=*/true);

    nlohmann::json detectedArr = nlohmann::json::array();
    for (const auto& item : detected) {
        detectedArr.push_back({
            {"id", item.id},
            {"name", item.name},
            {"exePath", item.exePath},
            {"openFolderArgs", item.openFolderArgs},
            {"selectFileArgs", item.selectFileArgs},
            {"installed", item.installed},
            {"isSystemDefault", item.isSystemDefault},
        });
    }

    return {
        {"success", true},
        {"mode", cfg.mode},
        {"presetId", cfg.presetId},
        {"customExePath", cfg.customExePath},
        {"customOpenFolderArgs", cfg.customOpenFolderArgs},
        {"customSelectFileArgs", cfg.customSelectFileArgs},
        {"systemDefaultExePath", WinUtils::wstringToUtf8(sysDef)},
        {"systemDefaultPresetId", sysDefPreset.empty() ? (sysDef.empty() ? "explorer" : "system_third_party") : sysDefPreset},
        {"effective", {
            {"configuredMode", effective.configuredMode},
            {"resolvedId", effective.resolvedId},
            {"displayName", effective.displayName},
            {"exePath", effective.exePath},
            {"valid", effective.valid},
            {"fallbackToExplorer", effective.fallbackToExplorer},
            {"fallbackReason", effective.fallbackReason},
        }},
        {"detected", std::move(detectedArr)},
    };
}

nlohmann::json FileManagerLauncher::updateConfigFromJson(const nlohmann::json& params) {
    if (!params.is_object()) {
        return {{"success", false}, {"error", "invalid params"}};
    }
    auto cfg = loadConfig();
    if (params.contains("mode") && params["mode"].is_string()) {
        cfg.mode = params["mode"].get<std::string>();
    }
    if (params.contains("presetId") && params["presetId"].is_string()) {
        cfg.presetId = params["presetId"].get<std::string>();
    }
    if (params.contains("customExePath") && params["customExePath"].is_string()) {
        cfg.customExePath = params["customExePath"].get<std::string>();
    }
    if (params.contains("customOpenFolderArgs") && params["customOpenFolderArgs"].is_string()) {
        cfg.customOpenFolderArgs = params["customOpenFolderArgs"].get<std::string>();
    }
    if (params.contains("customSelectFileArgs") && params["customSelectFileArgs"].is_string()) {
        cfg.customSelectFileArgs = params["customSelectFileArgs"].get<std::string>();
    }
    const bool saved = saveConfig(cfg);
    invalidateDetectedManagersCache();
    auto resp = getConfigAndDetectedJson(/*forceRefresh=*/true);
    resp["success"] = saved;
    return resp;
}

}  // namespace tools3000::core
